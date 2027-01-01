use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use weavon_core::Limits;
use weavon_core::locator::{Loc, Locator, PlainPath};
use weavon_core::revision::{Receipt, Sha256Digest};
use weavon_core::{Diagnostic, DiagnosticEntry, DiagnosticFix};

use crate::charts::{ChartError, ChartErrorKind};
use crate::texts;

/// The version of the block division that numbers the blocks `pN/bM` of a
/// PPTX file in an edit. It is the `segmentation_version` of the revisions
/// in a [`Receipt`].
pub const SEGMENTATION_VERSION: &str = "office-edit-1";

/// The settings of one edit.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct EditOptions {
    source_id: String,
    expected: Option<Sha256Digest>,
    limits: Limits,
}

impl EditOptions {
    /// Returns the settings of an edit of the source `source_id`, for
    /// example its path. The locators of the receipt and of the errors use
    /// `source_id` as their path.
    pub fn new(source_id: impl Into<String>) -> Self {
        EditOptions {
            source_id: source_id.into(),
            expected: None,
            limits: Limits::default(),
        }
    }

    /// Sets the SHA-256 digest that the input bytes must have. An edit of
    /// other bytes fails with `E_ADDRESS_STALE`.
    #[must_use]
    pub fn expect_sha256(mut self, digest: Sha256Digest) -> Self {
        self.expected = Some(digest);
        self
    }

    /// Sets the limits of the archive, its XML parts and its output.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Returns the identifier of the source.
    pub fn source_id(&self) -> &str {
        &self.source_id
    }

    /// Returns the digest that the input bytes must have.
    pub fn expected_sha256(&self) -> Option<Sha256Digest> {
        self.expected
    }

    /// Returns the limits.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }
}

/// The verified result of an edit.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct EditOutcome {
    pub(super) bytes: Vec<u8>,
    pub(super) receipt: Receipt,
    pub(super) touched_parts: Vec<String>,
    pub(super) untouched_entries: usize,
    pub(super) fill: Option<FillReport>,
    pub(super) warnings: Vec<Diagnostic>,
}

impl EditOutcome {
    /// Returns the bytes of the edited package.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Returns the bytes of the edited package.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Takes the verified package and its receipt without copying the changes.
    pub fn into_bytes_and_receipt(self) -> (Vec<u8>, Receipt) {
        (self.bytes, self.receipt)
    }

    /// Returns the receipt. It lists the input and output revisions, the
    /// changed parts, and the parts with a new locator.
    pub fn receipt(&self) -> &Receipt {
        &self.receipt
    }

    /// Returns the names of the package parts that the edit replaced, added
    /// or removed, in this order.
    pub fn touched_parts(&self) -> &[String] {
        &self.touched_parts
    }

    /// Returns the number of archive entries that are byte copies of the
    /// input entries. The verification counted them in the output.
    pub fn untouched_entries(&self) -> usize {
        self.untouched_entries
    }

    /// Returns the report of a template fill, or `None` for another edit.
    pub fn fill_report(&self) -> Option<&FillReport> {
        self.fill.as_ref()
    }

    /// Returns structured warnings emitted during the edit, for example when a
    /// formula could not be recalculated and was left uncached.
    pub fn warnings(&self) -> &[Diagnostic] {
        &self.warnings
    }

    /// Takes the verified package, its receipt, and any structured warnings.
    pub fn into_bytes_receipt_and_warnings(self) -> (Vec<u8>, Receipt, Vec<Diagnostic>) {
        (self.bytes, self.receipt, self.warnings)
    }
}

/// What a fill does when the document holds a placeholder with no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FillMode {
    /// Refuse the fill with `E_UNFILLED_PLACEHOLDER`.
    Strict,
    /// Keep the placeholder, and name it in [`FillReport::missing`].
    BestEffort,
}

/// The placeholders of a template fill.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FillReport {
    pub(super) filled: BTreeMap<String, usize>,
    pub(super) missing: BTreeSet<String>,
    pub(super) unused: BTreeSet<String>,
}

impl FillReport {
    /// Returns each filled key with the number of placeholders it filled.
    pub fn filled(&self) -> &BTreeMap<String, usize> {
        &self.filled
    }

    /// Returns the keys of the placeholders that have no value.
    pub fn missing(&self) -> &BTreeSet<String> {
        &self.missing
    }

    /// Returns the keys of the values that no placeholder uses.
    pub fn unused(&self) -> &BTreeSet<String> {
        &self.unused
    }
}

/// The new content of a spreadsheet cell.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum CellValue {
    /// No value. The cell keeps its style.
    Empty,
    /// A text, written as an inline string.
    Text(String),
    /// A finite number.
    Number(f64),
    /// A boolean.
    Bool(bool),
    /// A formula, with or without a leading `=`. Supported formulas are
    /// evaluated into cached `<v>` values on save, and unsupported formulas
    /// emit a `W_XLSX_FORMULA_UNCACHED` warning and rely on `fullCalcOnLoad`.
    Formula(String),
}

/// The kind of an [`EditError`]. Each kind has one stable code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EditErrorKind {
    /// The input bytes do not have the expected SHA-256 digest.
    Stale,
    /// The locator has a form that the edit cannot use.
    InvalidLocator,
    /// The locator or the name selects more than one part.
    AmbiguousLocator,
    /// The slide, block, shape, sheet, name or text does not exist.
    NotFound,
    /// The new value cannot be written, for example a number that is not
    /// finite or a character that XML does not allow.
    InvalidValue,
    /// The package holds content that the edit cannot keep valid.
    Unsupported,
    /// A strict fill found a placeholder with no value.
    UnfilledPlaceholder,
    /// The input is not a valid package of the format.
    Parse,
    /// The input or the output is larger than a limit.
    Limit,
    /// The output did not pass the check before it is returned.
    VerifyFailed,
}

impl EditErrorKind {
    /// Returns the stable code of the kind, by `docs/adr/0011-errors.md`.
    pub fn code(self) -> &'static str {
        match self {
            EditErrorKind::Stale => "E_ADDRESS_STALE",
            EditErrorKind::InvalidLocator => "E_INVALID_LOCATOR",
            EditErrorKind::AmbiguousLocator => "E_AMBIGUOUS_LOCATOR",
            EditErrorKind::NotFound => "E_NOT_FOUND",
            EditErrorKind::InvalidValue => "E_INVALID_VALUE",
            EditErrorKind::Unsupported => "E_UNSUPPORTED_EDIT",
            EditErrorKind::UnfilledPlaceholder => "E_UNFILLED_PLACEHOLDER",
            EditErrorKind::Parse => "E_PARSE",
            EditErrorKind::Limit => "E_LIMIT",
            EditErrorKind::VerifyFailed => "E_VERIFY_FAILED",
        }
    }
}

/// Why an edit returned no bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditError(Box<ErrorParts>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ErrorParts {
    kind: EditErrorKind,
    message: String,
    loc: Option<Loc>,
    secondary: Vec<(Loc, String)>,
}

impl EditError {
    #[cold]
    #[inline(never)]
    pub(super) fn new(kind: EditErrorKind, message: String) -> Self {
        EditError(Box::new(ErrorParts {
            kind,
            message,
            loc: None,
            secondary: Vec::new(),
        }))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn said(kind: EditErrorKind, id: u16, values: &[&dyn fmt::Display]) -> Self {
        EditError::new(kind, texts::said(id, values))
    }

    pub(super) fn at(mut self, locator: Locator) -> Self {
        self.0.loc = Some(Loc::Locator(locator));
        self
    }

    pub(super) fn with_secondary(mut self, locator: Locator, label: String) -> Self {
        self.0.secondary.push((Loc::Locator(locator), label));
        self
    }

    pub(super) fn in_output(mut self) -> Self {
        self.0.kind = EditErrorKind::VerifyFailed;
        self
    }

    pub(super) fn in_source(mut self, source_id: &str) -> Self {
        if self.0.loc.is_none() {
            self.0.loc = PlainPath::new(source_id).map(Loc::Path);
        }
        self
    }

    /// Returns the kind.
    pub fn kind(&self) -> EditErrorKind {
        self.0.kind
    }

    /// Returns the stable code of the kind.
    pub fn code(&self) -> &'static str {
        self.0.kind.code()
    }

    /// Returns the text for a person.
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// Returns the part of the input that the error is about. It is a
    /// locator, or the path of the source for an error about the whole file.
    pub fn loc(&self) -> Option<&Loc> {
        self.0.loc.as_ref()
    }

    /// Returns the other parts of the input that the error names, each with
    /// a label. For `E_AMBIGUOUS_LOCATOR`, these are the parts that the
    /// locator or the name can select.
    pub fn secondary(&self) -> &[(Loc, String)] {
        &self.0.secondary
    }

    /// Returns the diagnostic of the error, with `loc`, the secondary parts
    /// and, for a stale input, the fix.
    #[cold]
    #[inline(never)]
    pub fn to_diagnostic_entry(&self) -> DiagnosticEntry {
        let mut entry = DiagnosticEntry::from(Diagnostic::error(self.code(), &self.0.message));
        if let Some(loc) = &self.0.loc {
            entry = entry.with_loc(loc.clone());
        }
        for (loc, label) in &self.0.secondary {
            entry = entry.with_secondary_loc(loc.clone(), label.clone());
        }
        if self.0.kind == EditErrorKind::Stale {
            entry = entry.with_fix(DiagnosticFix::new(
                "Read the file again, then send the edit with its current SHA-256.",
            ));
        }
        entry
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code(), self.0.message)
    }
}

impl std::error::Error for EditError {}

impl From<ChartError> for EditError {
    fn from(error: ChartError) -> Self {
        let kind = match error.kind() {
            ChartErrorKind::Parse => EditErrorKind::Parse,
            ChartErrorKind::InvalidValue => EditErrorKind::InvalidValue,
            ChartErrorKind::Limit => EditErrorKind::Limit,
        };
        EditError::new(kind, error.message().to_owned())
    }
}

pub(super) type EditResult<T> = Result<T, EditError>;

pub(super) struct Budget {
    limit: usize,
    left: usize,
}

impl Budget {
    pub(super) fn new(limits: &Limits) -> Self {
        let bytes = limits.max_resource_size.min(limits.max_output_size);
        let limit = usize::try_from(bytes).unwrap_or(usize::MAX);
        Budget { limit, left: limit }
    }

    pub(super) fn left(&self) -> usize {
        self.left
    }

    pub(super) fn take(&mut self, len: usize) -> EditResult<()> {
        match self.left.checked_sub(len) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => Err(self.exceeded()),
        }
    }

    pub(super) fn exceeded(&self) -> EditError {
        edit_err!(
            Limit,
            "The edit makes more than {} bytes of new text",
            self.limit
        )
    }
}
