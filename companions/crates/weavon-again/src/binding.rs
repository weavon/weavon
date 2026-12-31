use crate::{
    Digest, Error, Pair, RefusalReason, SemanticKey, Slot, Workbook,
    decimal::Display,
    json::{self, Json, object},
    workbook::Entry,
};

/// A candidate supported by the supplied report history.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InferredBinding {
    pub(crate) key: SemanticKey,
    pub(crate) source: Display,
    pub(crate) report: Display,
    pub(crate) shape: Digest,
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) target: crate::Target,
    pub(crate) periods: usize,
}

impl InferredBinding {
    /// Return the semantic source key.
    pub fn key(&self) -> &SemanticKey {
        &self.key
    }
    /// Count the independent past pairs with no competing key.
    pub fn independent_matches(&self) -> usize {
        self.periods
    }
    pub(crate) fn new(slot: &Slot, entry: &Entry<'_>) -> Result<Self, RefusalReason> {
        let n = entry.cell.number()?;
        if slot.number.display.unit != n.display.unit
            || !slot.number.contains(slot.transform(n.value())?)
        {
            return Err(RefusalReason::NoMatch);
        }
        Ok(Self {
            key: entry.key.clone(),
            source: n.display.clone(),
            report: slot.number.display.clone(),
            shape: entry.shape,
            id: slot.id.clone(),
            label: slot.label.clone(),
            target: slot.target,
            periods: 0,
        })
    }
    pub(crate) fn check_slot(&self, slot: &Slot) -> Result<(), RefusalReason> {
        if self.id != slot.id
            || self.label != slot.label
            || self.target != slot.target
            || self.report != slot.number.display
        {
            return Err(RefusalReason::NoMatch);
        }
        Ok(())
    }
    pub(crate) fn check_book<'a>(&self, book: &'a Workbook) -> Result<Entry<'a>, RefusalReason> {
        let entry = book.lookup(&self.key)?;
        if self.shape != entry.shape || entry.cell.number()?.display != self.source {
            return Err(RefusalReason::NoMatch);
        }
        Ok(entry)
    }
    pub(crate) fn check_pair(&self, pair: Pair<'_>) -> Result<(), RefusalReason> {
        self.check_slot(pair.report)?;
        let entry = self.check_book(pair.workbook)?;
        if !pair
            .report
            .number
            .contains(pair.report.transform(entry.cell.number()?.value())?)
        {
            return Err(RefusalReason::NoMatch);
        }
        Ok(())
    }
}

/// A user's explicit choice, pinned to its original evidence.
/// Store the JSON in a trusted location. File digests do not authenticate a user.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfirmedBinding {
    pub(crate) binding: InferredBinding,
    period: String,
    report: crate::Revision,
    workbook: crate::Revision,
    part: String,
    start: usize,
    quote: Digest,
}
impl ConfirmedBinding {
    /// Record the user's choice only if the old source explains the printed value.
    pub fn confirm(pair: Pair<'_>, key: &SemanticKey) -> Result<Self, RefusalReason> {
        pair.report.guard()?;
        let entry = pair.workbook.lookup(key)?;
        let binding = InferredBinding::new(pair.report, &entry)?;
        Ok(Self {
            binding,
            period: pair.workbook.period.clone(),
            report: pair.report.revision.clone(),
            workbook: pair.workbook.revision.clone(),
            part: pair.report.part.clone(),
            start: pair.report.range.start,
            quote: Digest::of(pair.report.text.as_bytes()),
        })
    }
    /// Return the confirmed key.
    pub fn key(&self) -> &SemanticKey {
        self.binding.key()
    }
    pub(crate) fn validate(&self, pair: Pair<'_>) -> Result<(), RefusalReason> {
        let original = pair.workbook.period_id == crate::text::period_id(&self.period);
        if original
            && (pair.workbook.revision != self.workbook || pair.report.revision != self.report)
        {
            return Err(RefusalReason::StaleRevision);
        }
        self.binding.check_pair(pair)?;
        if original
            && (pair.report.part != self.part
                || pair.report.range.start != self.start
                || Digest::of(pair.report.text.as_bytes()) != self.quote)
        {
            return Err(RefusalReason::StaleRevision);
        }
        Ok(())
    }
    pub(crate) fn validate_destination(&self, book: &Workbook) -> Result<(), RefusalReason> {
        if book.period_id == crate::text::period_id(&self.period)
            || book.revision.digest == self.workbook.digest
        {
            return Err(RefusalReason::StaleRevision);
        }
        self.binding.check_book(book)?;
        Ok(())
    }
    /// Serialize the source and display contracts in stable field order.
    pub fn to_json(&self) -> String {
        use crate::wire::{labels, revision, rounding, unit};
        let display = |d: &Display| {
            object([
                ("unit", unit(&d.unit)),
                ("rounding", rounding(d)),
                ("symbol", Json::string(&d.symbol)),
                ("accounting", Json::Bool(d.accounting)),
            ])
        };
        let b = &self.binding;
        object([
            ("version", Json::Integer(1)),
            ("quantity_id", Json::string(&b.id)),
            ("label", Json::string(&b.label)),
            ("target", Json::string(format!("{:?}", b.target))),
            ("key", labels(&b.key)),
            (
                "key_digest",
                Json::string(Digest::of(labels(&b.key).render().as_bytes())),
            ),
            ("shape", Json::string(b.shape)),
            ("source_display", display(&b.source)),
            ("report_display", display(&b.report)),
            ("period", Json::string(&self.period)),
            ("report", revision(&self.report)),
            ("workbook", revision(&self.workbook)),
            ("part", Json::string(&self.part)),
            ("offset", Json::string(self.start)),
            ("block_digest", Json::string(self.quote)),
        ])
        .render()
    }
    /// Restore a saved record against the original pair. Reject changed or extra fields.
    pub fn from_json(text: &str, original: Pair<'_>) -> Result<Self, Error> {
        let parsed = json::parse(text).map_err(|_| Error::Binding)?;
        let key = parsed.get("key").ok_or(Error::Binding)?;
        let path = |name| -> Result<Vec<String>, Error> {
            let Some(Json::Array(parts)) = key.get(name) else {
                return Err(Error::Binding);
            };
            parts
                .iter()
                .map(|p| p.text().map(String::from).ok_or(Error::Binding))
                .collect()
        };
        let key = SemanticKey {
            sheet: key
                .get("sheet_or_table")
                .and_then(Json::text)
                .ok_or(Error::Binding)?
                .into(),
            row_label_path: path("row_path")?,
            col_label_path: path("col_path")?,
        };
        let binding = Self::confirm(original, &key).map_err(|_| Error::Binding)?;
        if parsed.render() != binding.to_json() {
            return Err(Error::Binding);
        }
        Ok(binding)
    }
}
