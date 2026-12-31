//! Conversion loss reports (`--loss-report` and `weavon audit`).
//!
//! A conversion can lose content that the target format cannot hold. This
//! module finds these losses and puts them in a [`LossReport`]:
//!
//! - [`analyze_document`] walks the document tree for one target format.
//!   It finds raw content that the target drops, attributes, tables, math,
//!   notes, citations, figures, images and text styles that the target
//!   flattens or degrades, and local images that are missing. Each event of
//!   a node has the exact source range of the node when the reader recorded
//!   node spans (see [`weavon_core::Context::set_track_source_spans`]).
//! - [`scan_office_package`] finds the parts of a DOCX, PPTX or ODT package
//!   that the reader drops or flattens: text boxes, SmartArt, shapes,
//!   charts, comments, tracked changes and custom styles.
//! - [`fold_conversion_messages`] changes the reader and writer warnings
//!   (log messages and structured diagnostics, for example
//!   `W_PDF_GLYPH_MISSING`) into events.
//! - [`fold_context_messages`] does the same with the warnings of a
//!   [`Context`]. A writer warning about one node, for example
//!   `W_PDF_MATH_FALLBACK`, gives the node path, the node kind and, for
//!   math, the full TeX.
//!
//! [`LossReport::render`] writes a report as text, JSON or SARIF 2.1.0.
//!
//! The rules of the target formats are a model of the writers. They tell
//! the author where to look. They do not replace a check of the output.

mod inventory;
mod office;
mod render;
mod target;
#[cfg(test)]
mod tests;
#[cfg_attr(
    not(any(
        feature = "format-office",
        feature = "format-html",
        all(test, feature = "format-markdown")
    )),
    allow(dead_code, reason = "shared XML helpers for office/html features")
)]
mod xml_ns;

use std::collections::BTreeMap;
use weavon_ast::slicing::{EditExt as _, SliceExt as _};

use weavon_ast::source::{NodeKind, NodePath, NodeRef, resolve};
use weavon_ast::{Inline, Pandoc};
use weavon_core::{
    ByteSpan, Context, Diagnostic, DiagnosticFormat, LogMessage, ReaderOptions, Result, Severity,
    SourceMap, SpanTable, TerminalText,
};

pub use inventory::inspect_conversion;
#[doc(hidden)]
pub use inventory::inspect_conversion_flags;
pub use target::analyze_document;

#[cold]
#[inline(never)]
pub(super) fn cold_word(row: usize, idx: usize) -> &'static str {
    weavon_data::cold::get(weavon_data::cold::AUDIT_RULES)
        .lines()
        .nth(row)
        .and_then(|line| line.split('\t').nth(idx))
        .unwrap_or_default()
}

/// Outcome state of one independently inventoried source item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InventoryState {
    /// Verified present in the written output.
    Kept,
    /// Present in the written output in altered, degraded, or flattened form.
    Changed,
    /// Excluded deliberately by default policy or an explicit option.
    OmittedOnPurpose,
    /// Absent from the written output or dropped during conversion.
    Lost,
    /// Recognized or unrecognized source part not verified against the written output.
    NotChecked,
}

impl InventoryState {
    /// All five inventory states.
    pub const ALL: [InventoryState; 5] = [
        InventoryState::Kept,
        InventoryState::Changed,
        InventoryState::OmittedOnPurpose,
        InventoryState::Lost,
        InventoryState::NotChecked,
    ];

    /// Returns the canonical snake_case name of this state.
    pub fn as_str(self) -> &'static str {
        cold_word(34, self as usize)
    }
}

/// One independently inventoried item or aspect of a source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryItem {
    /// The item kind, for example `body`, `header`, `comments`, `opc-part`, or `page-layout`.
    pub kind: String,
    /// The source part or file name when known.
    pub source: Option<String>,
    /// The verified outcome state in the written output.
    pub state: InventoryState,
    /// The number of matching source elements.
    pub count: u32,
    /// A short explanation of what was verified or missed.
    pub detail: String,
}

/// Totals of each [`InventoryState`] in a [`LossReport`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InventoryCounts {
    /// Items verified as kept.
    pub kept: usize,
    /// Items present in changed, degraded, or flattened form.
    pub changed: usize,
    /// Items omitted deliberately by policy or option.
    pub omitted_on_purpose: usize,
    /// Items verified absent or dropped.
    pub lost: usize,
    /// Items not verified against the written output.
    pub not_checked: usize,
}

/// One raw source input passed to [`inspect_conversion`].
#[derive(Debug, Clone, Copy)]
pub struct SourceInput<'a> {
    /// File name, or empty for standard input.
    pub name: &'a str,
    /// Input format name, for example `docx` or `pdf`.
    pub format: &'a str,
    /// Raw input bytes as read before conversion.
    pub bytes: &'a [u8],
}

/// The written output passed to [`inspect_conversion`] for verification.
#[derive(Debug, Clone, Copy)]
pub struct OutputArtifact<'a> {
    /// Target format name, for example `markdown`, `html`, `docx`, or `pdf`.
    pub format: &'a str,
    /// Exact bytes produced by the writer.
    pub bytes: &'a [u8],
    /// `true` when the writer replayed the source Office package verbatim.
    pub replayed_package: bool,
    /// `true` when an independent tool or visual comparison verified page layout.
    pub layout_verified: bool,
}

/// How much of the source content a conversion loses. The order is from
/// the smallest loss to the largest loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LossSeverity {
    /// The content stays, but its structure or style goes. For example, a
    /// `Div` with classes becomes its plain blocks.
    Flattened,
    /// The content stays in a weaker form. For example, a table cell that
    /// spans two columns becomes one cell.
    Degraded,
    /// The content is not in the output.
    Dropped,
}

impl LossSeverity {
    /// Each severity, from the smallest loss to the largest loss.
    pub const ALL: [LossSeverity; 3] = [
        LossSeverity::Flattened,
        LossSeverity::Degraded,
        LossSeverity::Dropped,
    ];

    /// Returns the lowercase name: `flattened`, `degraded` or `dropped`.
    pub fn as_str(self) -> &'static str {
        cold_word(35, self as usize)
    }

    /// Returns the SARIF 2.1.0 `level`: `error` for a drop, `warning` for
    /// a degradation and `note` for a flattened structure.
    pub fn sarif_level(self) -> &'static str {
        cold_word(36, self as usize)
    }
}

/// The kind of content that a loss event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LossCategory {
    /// Raw content of an other format: `RawBlock`, `RawInline` or skipped
    /// source text.
    RawContent,
    /// Identifiers, classes and key-value attributes of `Div` and `Span`.
    Attributes,
    /// Table structure: merged cells, head rows and cells with blocks.
    Table,
    /// TeX math.
    Math,
    /// Footnotes.
    Note,
    /// Citations.
    Citation,
    /// Figures and their captions.
    Figure,
    /// Images.
    Image,
    /// Text styles: strikeout, underline, small caps, subscript and
    /// superscript.
    Formatting,
    /// Missing or broken media files and resources.
    Media,
    /// Office drawing elements: text boxes, SmartArt, shapes and charts.
    OfficeElement,
    /// Tracked changes of an Office document.
    TrackedChange,
    /// Comments of an Office document.
    Comment,
    /// Custom paragraph and character styles.
    Style,
    /// Missing glyphs and font problems.
    Font,
    /// Source elements that the reader ignores.
    Element,
    /// Other warnings of the reader or the writer.
    Other,
}

impl LossCategory {
    /// Returns the kebab-case name, for example `raw-content`.
    pub fn as_str(self) -> &'static str {
        cold_word(33, self as usize)
    }
}

/// The step of the conversion that loses the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LossOrigin {
    /// The reader drops or flattens source content.
    Reader,
    /// The target format cannot hold a node of the document tree.
    Target,
    /// The writer reports a problem.
    Writer,
}

impl LossOrigin {
    /// Returns the lowercase name: `reader`, `target` or `writer`.
    pub fn as_str(self) -> &'static str {
        cold_word(37, self as usize)
    }
}

/// A range of source text. Lines and columns start at 1, and columns count
/// characters. The end is the position after the last character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossLocation {
    /// The file name. An empty name means standard input.
    pub file: String,
    /// The line of the first character.
    pub start_line: u32,
    /// The column of the first character.
    pub start_col: u32,
    /// The line of the end position.
    pub end_line: u32,
    /// The column of the end position.
    pub end_col: u32,
    /// `true` when the range comes from the source span of the node or from
    /// the reader. `false` when a text search found the range.
    pub exact: bool,
}

/// One loss of a conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossEvent {
    /// The stable code, for example `raw-block-dropped`.
    pub code: String,
    /// How much content goes.
    pub severity: LossSeverity,
    /// The kind of content.
    pub category: LossCategory,
    /// The step that loses the content.
    pub origin: LossOrigin,
    /// The message.
    pub message: String,
    /// The thing that the event is about: a raw format, a URL, a style
    /// name or an Office part.
    pub subject: Option<String>,
    /// The path of the node in the document tree.
    pub node_path: Option<NodePath>,
    /// The kind of the node.
    pub node_kind: Option<NodeKind>,
    /// The source range.
    pub location: Option<LossLocation>,
    /// The number of source elements of the event. An Office scan gives
    /// one event for all the elements of one kind.
    pub count: u32,
}

impl LossEvent {
    /// Makes an event with no node, no location and a count of 1.
    pub fn new(
        code: impl Into<String>,
        severity: LossSeverity,
        category: LossCategory,
        origin: LossOrigin,
        message: impl Into<String>,
    ) -> Self {
        Self::new_inner(code.into(), severity, category, origin, message.into())
    }

    #[cold]
    #[inline(never)]
    fn new_inner(
        code: String,
        severity: LossSeverity,
        category: LossCategory,
        origin: LossOrigin,
        message: String,
    ) -> Self {
        LossEvent {
            code,
            severity,
            category,
            origin,
            message,
            subject: None,
            node_path: None,
            node_kind: None,
            location: None,
            count: 1,
        }
    }

    /// Sets the subject.
    #[must_use]
    pub fn with_subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// Sets the location.
    #[must_use]
    pub fn with_location(mut self, location: Option<LossLocation>) -> Self {
        self.location = location;
        self
    }

    /// Sets the count.
    #[must_use]
    pub fn with_count(mut self, count: u32) -> Self {
        self.count = count;
        self
    }
}

struct Rule {
    severity: LossSeverity,
    category: LossCategory,
    id: u8,
}

impl Rule {
    const fn new(severity: LossSeverity, category: LossCategory, id: u8) -> Rule {
        Rule {
            severity,
            category,
            id,
        }
    }

    #[cold]
    #[inline(never)]
    fn event(&self, origin: LossOrigin, values: &[&str]) -> LossEvent {
        let line = weavon_data::cold::get(weavon_data::cold::AUDIT_RULES)
            .lines()
            .nth(self.id as usize)
            .unwrap_or_default();
        let (code, message) = line.split_once('\t').unwrap_or((line, ""));
        let mut out = String::new();
        let mut values = values.iter();
        for (index, part) in message.split('\t').enumerate() {
            if index > 0 {
                out.push_str(values.next().unwrap_or(&""));
            }
            out.push_str(part);
        }
        LossEvent::new(code, self.severity, self.category, origin, out)
    }
}

/// The totals of a [`LossReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossSummary {
    /// The number of events.
    pub events: usize,
    /// The number of events with [`LossSeverity::Dropped`].
    pub dropped: usize,
    /// The number of events with [`LossSeverity::Degraded`].
    pub degraded: usize,
    /// The number of events with [`LossSeverity::Flattened`].
    pub flattened: usize,
    /// The number of events of each category.
    pub categories: BTreeMap<LossCategory, usize>,
    /// The counts of each inventory state.
    pub inventory: InventoryCounts,
    /// The highest recorded severity, `not_checked` when unverified items remain,
    /// or `no_recorded_events` for a clean report.
    pub status: &'static str,
}

/// The loss events and independent source inventory of one conversion.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LossReport {
    /// The input format, for example `markdown`.
    pub source_format: String,
    /// The output format, for example `plain`.
    pub target_format: String,
    /// The events: reader events, then events of the document tree in
    /// document order, then writer events.
    pub events: Vec<LossEvent>,
    /// Independently inventoried source items and their verified output states.
    pub inventory: Vec<InventoryItem>,
}

impl LossReport {
    /// Makes a report. A writer event about a resource that a reader event
    /// already reports as missing goes, so that one missing image gives one
    /// event. A writer event about dropped raw content goes when an event of
    /// the document tree already reports a dropped raw element, so that one
    /// raw block gives one event. Each tree event pairs with one writer
    /// event, so a writer event with no pair stays.
    pub fn new(
        source_format: impl Into<String>,
        target_format: impl Into<String>,
        events: Vec<LossEvent>,
    ) -> Self {
        Self::new_inner(source_format.into(), target_format.into(), events)
    }

    #[cold]
    #[inline(never)]
    fn new_inner(source_format: String, target_format: String, mut events: Vec<LossEvent>) -> Self {
        let mut media: Vec<(bool, String)> = Vec::new();
        for event in &events {
            if event.category != LossCategory::Media {
                continue;
            }
            let Some(subject) = event.subject.as_ref() else {
                continue;
            };
            if event.origin != LossOrigin::Writer {
                media.push((false, subject.clone()));
            } else if event.severity == LossSeverity::Dropped {
                media.push((true, subject.clone()));
            }
        }
        events.retain(|event| {
            !(event.category == LossCategory::Media
                && event.origin == LossOrigin::Writer
                && event
                    .subject
                    .as_ref()
                    .is_some_and(|s| media.iter().any(|(w, m)| !*w && m == s)))
        });
        for event in &mut events {
            if event.category == LossCategory::Media
                && event.origin != LossOrigin::Writer
                && event
                    .subject
                    .as_ref()
                    .is_some_and(|s| media.iter().any(|(w, m)| *w && m == s))
            {
                event.severity = LossSeverity::Dropped;
            }
        }
        let events = drop_paired_raw_events(events);
        let events = drop_paired_math_events(events);
        LossReport {
            source_format,
            target_format,
            events,
            inventory: Vec::new(),
        }
    }

    /// Attaches the independently collected source inventory items.
    #[must_use]
    pub fn with_inventory(mut self, inventory: Vec<InventoryItem>) -> Self {
        self.inventory = inventory;
        self
    }

    /// Returns counts for each [`InventoryState`] across [`Self::inventory`].
    #[cold]
    #[inline(never)]
    pub fn inventory_counts(&self) -> InventoryCounts {
        let mut counts = InventoryCounts::default();
        for item in &self.inventory {
            match item.state {
                InventoryState::Kept => counts.kept += 1,
                InventoryState::Changed => counts.changed += 1,
                InventoryState::OmittedOnPurpose => counts.omitted_on_purpose += 1,
                InventoryState::Lost => counts.lost += 1,
                InventoryState::NotChecked => counts.not_checked += 1,
            }
        }
        counts
    }

    /// Returns the largest severity, or `None` for a report with no event.
    pub fn worst(&self) -> Option<LossSeverity> {
        self.events.iter().map(|event| event.severity).max()
    }

    /// Returns the totals.
    #[cold]
    #[inline(never)]
    pub fn summary(&self) -> LossSummary {
        let [dropped, degraded, flattened] = self.counts();
        let mut categories = BTreeMap::new();
        for (cat, count) in self.categories() {
            categories.insert(cat, count);
        }
        LossSummary {
            events: self.events.len(),
            dropped,
            degraded,
            flattened,
            categories,
            inventory: self.inventory_counts(),
            status: self.status(),
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn counts(&self) -> [usize; 3] {
        let mut counts = [0; 3];
        for event in &self.events {
            let i = match event.severity {
                LossSeverity::Dropped => 0,
                LossSeverity::Degraded => 1,
                LossSeverity::Flattened => 2,
            };
            counts[i] += 1;
        }
        counts
    }

    #[cold]
    #[inline(never)]
    fn categories(&self) -> Vec<(LossCategory, usize)> {
        let mut counts: Vec<(LossCategory, usize)> = Vec::new();
        for event in &self.events {
            match counts.binary_search_by_key(&event.category, |&(category, _)| category) {
                Ok(at) => counts.at_mut(at).1 += 1,
                Err(at) => counts.insert_at(at, (event.category, 1)),
            }
        }
        counts
    }

    #[cold]
    #[inline(never)]
    fn status(&self) -> &'static str {
        let worst = self.worst();
        let inv = self.inventory_counts();
        if worst == Some(LossSeverity::Dropped) || inv.lost > 0 {
            return "dropped";
        }
        if let Some(worst) = worst {
            return worst.as_str();
        }
        if inv.changed > 0 {
            return "changed";
        }
        if inv.not_checked > 0 {
            return "not_checked";
        }
        "no_recorded_events"
    }

    /// Writes the report in one of the three forms. `color` adds terminal
    /// colors to the text form.
    ///
    /// ```
    /// use weavon::DiagnosticFormat;
    /// use weavon::audit::LossReport;
    ///
    /// let report = LossReport::new("a\u{1b}[2J", "plain", Vec::new());
    /// let text: String = report.render(DiagnosticFormat::Human, true, "1.0.0");
    /// assert!(text.starts_with("\u{1b}[1mLoss report\u{1b}[0m a\u{241b}[2J -> plain"));
    /// ```
    pub fn render(&self, format: DiagnosticFormat, color: bool, tool_version: &str) -> String {
        match format {
            DiagnosticFormat::Human => self.render_terminal(color).into_string(),
            DiagnosticFormat::Json => render::json(self),
            DiagnosticFormat::Sarif => render::sarif(self, tool_version),
        }
    }

    /// Writes the text form as [`TerminalText`]. `color` adds terminal
    /// colors.
    pub fn render_terminal(&self, color: bool) -> TerminalText {
        render::human(self, color)
    }
}

/// The smallest loss that makes `weavon audit` fail (`--fail-on`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FailOn {
    /// A dropped element fails.
    #[default]
    Dropped,
    /// A degraded or dropped element fails.
    Degraded,
    /// Each event fails.
    Any,
    /// No event fails.
    Never,
}

impl FailOn {
    /// Returns the threshold for a `--fail-on` value: `dropped`, `degraded`,
    /// `any` or `never`.
    pub fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value,
            "dropped" => Some(FailOn::Dropped),
            "degraded" => Some(FailOn::Degraded),
            "any" => Some(FailOn::Any),
            "never" => Some(FailOn::Never),
            _ => None,
        }
    }

    /// Returns `true` when the report has an event or inventory item at or
    /// above this threshold. Under [`FailOn::Any`], any `lost`, `changed`, or
    /// `not_checked` inventory item also fails.
    #[cold]
    #[inline(never)]
    pub fn fails(self, report: &LossReport) -> bool {
        let worst = report.worst();
        let inv = report.inventory_counts();
        match self {
            FailOn::Dropped => worst >= Some(LossSeverity::Dropped) || inv.lost > 0,
            FailOn::Degraded => worst >= Some(LossSeverity::Degraded) || inv.lost > 0,
            FailOn::Any => {
                worst.is_some() || inv.lost > 0 || inv.changed > 0 || inv.not_checked > 0
            }
            FailOn::Never => false,
        }
    }
}

/// The settings of [`analyze_document`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditOptions {
    /// The writer of the output, for example `plain` or `docx`. Extension
    /// changes such as `+raw_html` are ignored. For PDF output, give the
    /// intermediate writer of the PDF engine (`latex`, `html`, `typst`,
    /// `context` or `ms`), or `embedded` for the embedded engine. `pdf`
    /// alone gives `latex`.
    pub target: String,
    /// `true` when a citation processor (`--citeproc`) made the text of
    /// the citations, so that each target can show them.
    pub citations_processed: bool,
    /// The folders for relative image paths. An image that is in none of
    /// them is missing. An empty list turns the check off.
    pub media_dirs: Vec<String>,
}

/// Returns the events of the parts of an Office package that the reader
/// drops or flattens. `format` is `docx`, `pptx` or `odt`; another format,
/// or bytes that are not a package, give no event.
///
/// The tracked changes and comments of a DOCX file stay in the document
/// only with `--track-changes=all`. Custom styles stay only with the
/// `styles` extension.
///
/// # Errors
///
/// The scan stops with the error of [`Context::check_deadline`] when the
/// conversion deadline passes or the conversion is cancelled.
pub fn scan_office_package(
    bytes: &[u8],
    format: &str,
    reader_options: &ReaderOptions,
    context: &Context,
) -> Result<Vec<LossEvent>> {
    office::scan(bytes, format, reader_options, context)
}

/// Returns the events of the reader and writer warnings of a conversion.
///
/// The log messages that tell of a loss (for example a resource that the
/// writer cannot fetch, TeX math that it cannot convert, or skipped source
/// text) and each structured warning or error (for example
/// `W_PDF_GLYPH_MISSING`) give one event each. A raw block that the writer
/// does not render is not folded: [`analyze_document`] reports it with its
/// source range.
#[cold]
#[inline(never)]
pub fn fold_conversion_messages(
    log: &[LogMessage],
    diagnostics: &[Diagnostic],
    sources: &SourceMap,
) -> Vec<LossEvent> {
    let mut events = Vec::new();
    for msg in log {
        if let Some(ev) = fold_log_message(msg) {
            events.push(ev);
        }
    }
    for diagnostic in diagnostics {
        if is_loss(diagnostic) {
            events.push(fold_diagnostic(diagnostic, sources));
        }
    }
    events
}

/// Returns the events of the log messages and the diagnostics of
/// `context`, as [`fold_conversion_messages`] does. An event of a diagnostic
/// about one node (see [`Context::diagnostic_node`]) gets the path of the
/// node. When `doc` is the document that the writer got, the event also
/// gets the kind of the node, and a math node gives its full TeX as the
/// subject. When the diagnostic has no source span, the event gets the
/// approximate location of the nearest ancestor of the node with a recorded
/// span.
#[cold]
#[inline(never)]
pub fn fold_context_messages(context: &Context, doc: Option<&Pandoc>) -> Vec<LossEvent> {
    let mut events = Vec::new();
    for msg in context.log() {
        if let Some(ev) = fold_log_message(msg) {
            events.push(ev);
        }
    }
    for (index, diagnostic) in context.diagnostics().iter().enumerate() {
        if !is_loss(diagnostic) {
            continue;
        }
        let mut event = fold_diagnostic(diagnostic, context.source_map());
        if let Some(path) = context.diagnostic_node(index) {
            let node = doc.and_then(|doc| resolve(&doc.blocks, path));
            event.node_kind = node.map(NodeRef::kind);
            if let Some(Inline::Math(_, tex)) = node.and_then(NodeRef::as_inline) {
                event.subject = Some(tex.to_string());
            }
            if event.location.is_none() {
                event.location =
                    ancestor_location(path, context.span_table(), context.source_map());
            }
            event.node_path = Some(path.clone());
        }
        events.push(event);
    }
    events
}

/// Returns `true` for a diagnostic that tells of a loss: a warning or an
/// error.
fn is_loss(diagnostic: &Diagnostic) -> bool {
    matches!(diagnostic.severity, Severity::Error | Severity::Warning)
}

/// Returns the approximate location of the nearest ancestor of `path` with
/// a recorded span.
fn ancestor_location(
    path: &NodePath,
    spans: &SpanTable,
    sources: &SourceMap,
) -> Option<LossLocation> {
    let mut parent = path.parent();
    while let Some(ancestor) = parent {
        if let Some(entry) = spans.entry(&ancestor) {
            return loss_location(sources, sources.map_reader_span(entry.span)?, false);
        }
        parent = ancestor.parent();
    }
    None
}

fn loss_location(sources: &SourceMap, span: ByteSpan, exact: bool) -> Option<LossLocation> {
    let range = sources.lookup_range(span)?;
    Some(LossLocation {
        file: range.file_name,
        start_line: range.start.line,
        start_col: range.start.col,
        end_line: range.end.line,
        end_col: range.end.col,
        exact,
    })
}

#[cold]
#[inline(never)]
fn fold_log_message(message: &LogMessage) -> Option<LossEvent> {
    use LossCategory as C;
    use LossOrigin::{Reader as R, Writer as W};
    use LossSeverity::{Degraded as Deg, Dropped as Drp};
    let (code, sev, cat, origin, subject) = match message {
        LogMessage::SkippedContent(s, _) => ("skipped-content", Drp, C::RawContent, R, Some(s)),
        LogMessage::IgnoredElement(s) => ("ignored-element", Drp, C::Element, R, Some(s)),
        LogMessage::UnexpectedXmlElement(s, _) => {
            ("unexpected-element", Drp, C::Element, R, Some(s))
        }
        LogMessage::DocxParserWarning(_) => ("docx-parser-warning", Deg, C::OfficeElement, R, None),
        LogMessage::CouldNotFetchResource(s, _) => {
            ("resource-not-fetched", Drp, C::Media, W, Some(s))
        }
        LogMessage::CouldNotDetermineImageSize(s, _) | LogMessage::CouldNotConvertImage(s, _) => {
            ("image-not-converted", Deg, C::Media, W, Some(s))
        }
        LogMessage::CouldNotConvertTexMath(s, _) => {
            ("tex-math-not-converted", Deg, C::Math, W, Some(s))
        }
        LogMessage::MissingCharacter(s) => ("missing-character", Deg, C::Font, W, Some(s)),
        _ => return None,
    };
    let mut event = LossEvent::new(code, sev, cat, origin, message.text());
    event.subject = subject.map(ToString::to_string);
    if let LogMessage::SkippedContent(_, pos) = message {
        event.location = Some(LossLocation {
            file: pos.source.to_string(),
            start_line: pos.line,
            start_col: pos.column,
            end_line: pos.line,
            end_col: pos.column,
            exact: false,
        });
    }
    Some(event)
}

#[inline(never)]
fn ascii_contains_ci(haystack: &str, needle: &str) -> bool {
    !needle.is_empty()
        && haystack
            .as_bytes()
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Removes each writer event about dropped raw content that pairs with a
/// tree event about a dropped or degraded raw element. A tree event pairs
/// first with a writer event whose code names its raw format (`html` in
/// `W_PDF_RAW_HTML_IGNORED`). A tree event of another format than HTML
/// else pairs with a writer event that does not name HTML.
fn drop_paired_raw_events(events: Vec<LossEvent>) -> Vec<LossEvent> {
    drop_pairs(
        events,
        |event| {
            event.category == LossCategory::RawContent
                && event.origin == LossOrigin::Target
                && event.severity != LossSeverity::Flattened
        },
        |event| {
            event.category == LossCategory::RawContent
                && event.origin == LossOrigin::Writer
                && event.severity == LossSeverity::Dropped
        },
        |target, writers| {
            let format = target.subject.as_deref().unwrap_or_default();
            let named = writers
                .iter()
                .find(|(_, event)| ascii_contains_ci(&event.code, format));
            let other = || {
                writers.iter().find(|(_, event)| {
                    !format.eq_ignore_ascii_case("HTML") && !ascii_contains_ci(&event.code, "HTML")
                })
            };
            named.or_else(other).map(|&(index, _)| index)
        },
    )
}

/// Removes each writer math-conversion event (`tex-math-not-converted`) that
/// pairs with a tree event (`math-degraded`), preventing double counting of the
/// same math expression in targets like `plain`.
fn drop_paired_math_events(events: Vec<LossEvent>) -> Vec<LossEvent> {
    drop_pairs(
        events,
        |event| event.category == LossCategory::Math && event.origin == LossOrigin::Target,
        |event| event.category == LossCategory::Math && event.origin == LossOrigin::Writer,
        |target, writers| {
            let same = |event: &LossEvent| event.subject == target.subject;
            let mut equal = writers.iter();
            let equal = equal.find(|(_, event)| target.subject.is_some() && same(event));
            equal.or_else(|| writers.first()).map(|&(index, _)| index)
        },
    )
}

type PickPair = fn(&LossEvent, &[(usize, &LossEvent)]) -> Option<usize>;

#[cold]
#[inline(never)]
fn drop_pairs(
    events: Vec<LossEvent>,
    is_tree: fn(&LossEvent) -> bool,
    is_writer: fn(&LossEvent) -> bool,
    pick: PickPair,
) -> Vec<LossEvent> {
    let mut drop = vec![false; events.len()];
    let mut writers: Vec<(usize, &LossEvent)> = Vec::new();
    for (idx, event) in events.iter().enumerate() {
        if is_writer(event) {
            writers.push((idx, event));
        }
    }
    for target in &events {
        if is_tree(target)
            && let Some(index) = pick(target, &writers)
        {
            *drop.at_mut(index) = true;
            writers.retain(|&(at, _)| at != index);
        }
    }
    let mut kept = Vec::with_capacity(events.len());
    for (idx, event) in events.into_iter().enumerate() {
        if !drop[idx] {
            kept.push(event);
        }
    }
    kept
}

#[cold]
#[inline(never)]
fn fold_diagnostic(diagnostic: &Diagnostic, sources: &SourceMap) -> LossEvent {
    let code = diagnostic.code.as_str();
    let (severity, category) = if code.eq_ignore_ascii_case("W_PDF_MATH_FALLBACK") {
        (LossSeverity::Degraded, LossCategory::Math)
    } else if ascii_contains_ci(code, "GLYPH") || ascii_contains_ci(code, "FONT") {
        (LossSeverity::Degraded, LossCategory::Font)
    } else if ascii_contains_ci(code, "RAW") {
        (LossSeverity::Dropped, LossCategory::RawContent)
    } else if ascii_contains_ci(code, "IMAGE")
        || ascii_contains_ci(code, "MEDIA")
        || ascii_contains_ci(code, "RESOURCE")
    {
        (LossSeverity::Dropped, LossCategory::Media)
    } else if diagnostic.severity == Severity::Error {
        (LossSeverity::Dropped, LossCategory::Other)
    } else {
        (LossSeverity::Degraded, LossCategory::Other)
    };
    let location = diagnostic
        .primary
        .and_then(|span| loss_location(sources, span, true));
    LossEvent::new(
        diagnostic.code.clone(),
        severity,
        category,
        LossOrigin::Writer,
        diagnostic.message.clone(),
    )
    .with_location(location)
}
