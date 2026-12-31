use crate::text::{period_id, visible_label};
use crate::{Digest, Error, Number, RefusalReason};
use std::{collections::BTreeSet, ops::Range};

/// A file digest and the analysis that produced the selections.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Revision {
    pub(crate) source: String,
    pub(crate) digest: Digest,
    pub(crate) analysis: String,
}
impl Revision {
    /// Hash the original file bytes. Use the adapter's segmentation version.
    pub fn new(source: &str, bytes: &[u8], analysis: &str) -> Result<Self, Error> {
        if source.trim().is_empty()
            || source.contains('#')
            || source.chars().any(|c| c.is_ascii_control())
            || analysis.trim().is_empty()
        {
            return Err(Error::Input);
        }
        Ok(Self {
            source: source.into(),
            digest: Digest::of(bytes),
            analysis: analysis.into(),
        })
    }
    /// Return the SHA-256 digest of the source.
    pub fn digest(&self) -> Digest {
        self.digest
    }
    /// Return the source identifier.
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// The full label paths identify the quantity across periods.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SemanticKey {
    /// Exact sheet name.
    pub sheet: String,
    /// Row ancestors followed by the leaf label.
    pub row_label_path: Vec<String>,
    /// Column ancestors followed by the leaf label.
    pub col_label_path: Vec<String>,
}

/// Status from the workbook adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Cell {
    /// Literal numeric cell.
    Value(Number),
    /// The evaluator returned a trusted result.
    Evaluated(Number),
    /// No trusted cached result.
    Stale,
    /// The evaluator reached its calculation limit.
    BudgetExhausted,
    /// The evaluator could not compute the formula.
    Unevaluated,
    /// An empty or nonnumeric cell.
    Blank,
}
impl Cell {
    pub(crate) fn number(&self) -> Result<&Number, RefusalReason> {
        match self {
            Self::Value(n) | Self::Evaluated(n) => Ok(n),
            Self::BudgetExhausted => Err(RefusalReason::FormulaBudgetExhausted),
            Self::Stale => Err(RefusalReason::StaleCache),
            Self::Unevaluated => Err(RefusalReason::UnevaluatedFormula),
            Self::Blank => Err(RefusalReason::MissingRequiredSource),
        }
    }
}

fn valid_paths(paths: &[Vec<String>]) -> bool {
    !paths.is_empty()
        && paths
            .iter()
            .all(|p| !p.is_empty() && p.iter().all(|s| !visible_label(s).is_empty()))
}
fn fingerprint(rows: &[Vec<String>], cols: &[Vec<String>]) -> Digest {
    let mut encoded = Vec::new();
    for axis in [rows, cols] {
        encoded.extend((axis.len() as u64).to_be_bytes());
        for path in axis {
            encoded.extend((path.len() as u64).to_be_bytes());
            for label in path {
                encoded.extend((label.len() as u64).to_be_bytes());
                encoded.extend(label.as_bytes());
            }
        }
    }
    Digest::of(&encoded)
}

fn address(mut col: usize, row: usize) -> String {
    let mut name = String::new();
    while col > 0 {
        col -= 1;
        name.insert(0, (b'A' + (col % 26) as u8) as char);
        col /= 26;
    }
    format!("{name}{row}")
}

/// A rectangular region with ordered row and column labels.
#[derive(Clone, Debug)]
pub struct Sheet {
    name: String,
    rows: Vec<Vec<String>>,
    cols: Vec<Vec<String>>,
    cells: Vec<Vec<Cell>>,
    origin: (usize, usize),
    shape: Digest,
}

impl Sheet {
    /// Create a table. The origin is the one-based row and column of its first data cell.
    pub fn new(
        name: &str,
        origin: (usize, usize),
        rows: Vec<Vec<String>>,
        cols: Vec<Vec<String>>,
        cells: Vec<Vec<Cell>>,
    ) -> Result<Self, Error> {
        if name.trim().is_empty()
            || name.contains(['#', '/', '\\', '?', '*', '[', ']', ':'])
            || name.chars().any(|c| c.is_ascii_control())
            || !valid_paths(&rows)
            || !valid_paths(&cols)
            || origin.0 == 0
            || origin.1 == 0
            || rows.len() > 1_048_577usize.saturating_sub(origin.0)
            || cols.len() > 16_385usize.saturating_sub(origin.1)
            || cells.len() != rows.len()
            || cells.iter().any(|r| r.len() != cols.len())
        {
            return Err(Error::Input);
        }
        let shape = fingerprint(&rows, &cols);
        Ok(Self {
            name: name.into(),
            origin,
            rows,
            cols,
            cells,
            shape,
        })
    }
    /// Return the digest of the ordered label paths and dimensions.
    pub fn shape(&self) -> Digest {
        self.shape
    }
    /// Get a key at zero-based indices within this grid.
    pub fn key(&self, row: usize, col: usize) -> Option<SemanticKey> {
        Some(SemanticKey {
            sheet: self.name.clone(),
            row_label_path: self.rows.get(row)?.clone(),
            col_label_path: self.cols.get(col)?.clone(),
        })
    }
    fn entry(&self, row: usize, col: usize) -> Entry<'_> {
        Entry {
            key: SemanticKey {
                sheet: self.name.clone(),
                row_label_path: self.rows[row].clone(),
                col_label_path: self.cols[col].clone(),
            },
            shape: self.shape,
            cell: &self.cells[row][col],
            part: format!(
                "{}/{}",
                self.name,
                address(col + self.origin.1, row + self.origin.0)
            ),
        }
    }
}
pub(crate) struct Entry<'a> {
    pub key: SemanticKey,
    pub shape: Digest,
    pub cell: &'a Cell,
    pub part: String,
}

/// A workbook snapshot. The period label identifies independent observations.
#[derive(Clone, Debug)]
pub struct Workbook {
    pub(crate) revision: Revision,
    pub(crate) period: String,
    pub(crate) period_id: String,
    sheets: Vec<Sheet>,
}
impl Workbook {
    /// Validate the sheet names and period. An empty workbook represents missing data.
    pub fn new(revision: Revision, period: &str, sheets: Vec<Sheet>) -> Result<Self, Error> {
        let mut seen = BTreeSet::new();
        let period_id = period_id(period);
        if period_id.is_empty() || sheets.iter().any(|s| !seen.insert(s.name.to_lowercase())) {
            return Err(Error::Input);
        }
        Ok(Self {
            revision,
            period: period.trim().into(),
            period_id,
            sheets,
        })
    }
    /// Return the read-time revision.
    pub fn revision(&self) -> &Revision {
        &self.revision
    }
    pub(crate) fn entries(&self) -> impl Iterator<Item = Entry<'_>> {
        self.sheets.iter().flat_map(|s| {
            (0..s.rows.len()).flat_map(move |r| (0..s.cols.len()).map(move |c| s.entry(r, c)))
        })
    }
    pub(crate) fn lookup(&self, key: &SemanticKey) -> Result<Entry<'_>, RefusalReason> {
        for label in std::iter::once(&key.sheet)
            .chain(&key.row_label_path)
            .chain(&key.col_label_path)
        {
            if let Some(reason) = crate::attestation::in_label(label) {
                return Err(reason);
            }
        }
        let s = self
            .sheets
            .iter()
            .find(|s| s.name == key.sheet)
            .ok_or(RefusalReason::MissingRequiredSource)?;
        let find = |axis: &[Vec<String>], path: &Vec<String>| {
            let normalized: Vec<_> = path.iter().map(|s| visible_label(s)).collect();
            let mut matches = axis.iter().enumerate().filter(|(_, p)| {
                p.len() == normalized.len()
                    && p.iter()
                        .zip(&normalized)
                        .all(|(a, b)| visible_label(a) == *b)
            });
            let (index, original) = matches.next().ok_or(RefusalReason::MissingRequiredSource)?;
            if matches.next().is_some() {
                return Err(RefusalReason::AmbiguousMatch);
            }
            if original != path {
                return Err(RefusalReason::MissingRequiredSource);
            }
            Ok(index)
        };
        Ok(s.entry(
            find(&s.rows, &key.row_label_path)?,
            find(&s.cols, &key.col_label_path)?,
        ))
    }
}

/// The host identifies the field before numeric discovery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    /// A level in report prose.
    Level,
    /// A signed change in report prose.
    Change,
    /// An unsigned magnitude whose direction comes from the signed workbook change.
    Magnitude,
    /// A report table cell.
    Table,
    /// A chart label.
    Chart,
    /// A signature or initials field.
    Signature,
    /// A signature date.
    DateSigned,
    /// A declaration or attestation.
    Attestation,
    /// A consent field.
    Consent,
}

/// One recurring quantity in a report block.
#[derive(Clone, Debug)]
pub struct Slot {
    pub(crate) revision: Revision,
    pub(crate) id: String,
    pub(crate) part: String,
    pub(crate) label: String,
    pub(crate) target: Target,
    pub(crate) text: String,
    pub(crate) range: Range<usize>,
    pub(crate) number: Number,
    pub(crate) benchmark: Option<Number>,
}

impl Slot {
    /// Pin a stable quantity ID and label to a one-based document block.
    /// The text initially contains only the printed number.
    pub fn new(
        revision: Revision,
        id: &str,
        block: u32,
        label: &str,
        target: Target,
        number: Number,
    ) -> Result<Self, Error> {
        if block == 0
            || label.trim().is_empty()
            || id.len() > 128
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
        {
            return Err(Error::Input);
        }
        Ok(Self {
            revision,
            id: id.into(),
            part: format!("b{block}"),
            label: label.into(),
            target,
            text: number.raw.clone(),
            range: 0..number.raw.len(),
            number,
            benchmark: None,
        })
    }
    /// Use a fixed reference for a level compared with a budget or threshold.
    pub fn against(mut self, benchmark: Number) -> Result<Self, Error> {
        if self.target != Target::Level || benchmark.display.unit != self.number.display.unit {
            return Err(Error::Input);
        }
        self.benchmark = Some(benchmark);
        Ok(self)
    }
    /// Pin the block to a one-based page.
    pub fn on_page(mut self, page: u32) -> Result<Self, Error> {
        if page == 0 || self.part.contains('/') {
            return Err(Error::Input);
        }
        self.part = format!("p{page}/{}", self.part);
        Ok(self)
    }
    /// Supply the full block and the byte offset of this exact occurrence.
    pub fn in_text(mut self, text: &str, start: usize) -> Result<Self, Error> {
        let range = start
            ..start
                .checked_add(self.number.raw.len())
                .ok_or(Error::Input)?;
        if text.get(range.clone()) != Some(self.number.raw.as_str()) {
            return Err(Error::Input);
        }
        let before = &text[..range.start];
        let after = &text[range.end..];
        let continues_number = |chars: &mut dyn Iterator<Item = char>| match chars.next() {
            Some(c) if c.is_ascii_digit() => true,
            Some('.' | ',' | '\u{202f}' | '\u{a0}' | '\'') => {
                chars.next().is_some_and(|c| c.is_ascii_digit())
            }
            _ => false,
        };
        if continues_number(&mut before.chars().rev())
            || continues_number(&mut after.chars())
            || self.number.partial_span(before, after)
        {
            return Err(Error::Input);
        }
        self.text = text.to_owned();
        self.range = range;
        Ok(self)
    }
    /// Return the read-time revision.
    pub fn revision(&self) -> &Revision {
        &self.revision
    }
    /// Return the block locator.
    pub fn locator(&self) -> String {
        format!("{}#{}", self.revision.source, self.part)
    }
    pub(crate) fn transform(
        &self,
        mut value: crate::Decimal,
    ) -> Result<crate::Decimal, RefusalReason> {
        if self.target == Target::Magnitude {
            value.amount = value.amount.checked_abs().ok_or(RefusalReason::NoMatch)?;
        }
        Ok(value)
    }
    pub(crate) fn guard(&self) -> Result<(), RefusalReason> {
        use RefusalReason::{AttestationRequired, SignatureOrAttestationForbidden};
        match self.target {
            Target::Signature => return Err(SignatureOrAttestationForbidden),
            Target::DateSigned | Target::Attestation | Target::Consent => {
                return Err(AttestationRequired);
            }
            _ => {}
        }
        for s in [&self.label, &self.id, &self.locator()] {
            if let Some(reason) = crate::attestation::in_label(s) {
                return Err(reason);
            }
        }
        if let Some(reason) = crate::attestation::in_prose(&self.text) {
            return Err(reason);
        }
        Ok(())
    }
}

/// The report slot and its source for one past period.
#[derive(Clone, Copy, Debug)]
pub struct Pair<'a> {
    /// The report under analysis.
    pub report: &'a Slot,
    /// The workbook for the same period.
    pub workbook: &'a Workbook,
}
