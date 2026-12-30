use std::str::FromStr;

use super::ResolutionError;
use super::vocabulary::SourceBlockFormat;
use crate::attestation;
use crate::decimal::Decimal;
use crate::json::Writer;
use crate::names::{FormulaText, InvalidText, NonEmptyText, QuantityId, wire_enum};
use crate::selection::{CellSelection, Selection};
use crate::unit::Unit;

/// The author of a tracked change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackChanges {
    /// The name of the author.
    pub author: NonEmptyText,
    /// The date of the change.
    pub date: Option<NonEmptyText>,
}

/// The new content of a spreadsheet cell.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    /// A text.
    Text(String),
    /// A number.
    Number(CellNumber),
    /// A boolean.
    Bool(bool),
    /// A formula.
    Formula(FormulaText),
    /// No value.
    Empty,
}

/// A finite number, as a spreadsheet stores it.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct CellNumber(f64);

impl CellNumber {
    /// Returns `value`, or `None` when it is not finite.
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then_some(CellNumber(value))
    }
}

/// The state of a checkbox. No other value, such as `maybe`, exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckboxValue {
    /// The box has a mark.
    Checked,
    /// The box has no mark.
    Unchecked,
}

impl From<bool> for CheckboxValue {
    fn from(checked: bool) -> Self {
        if checked {
            CheckboxValue::Checked
        } else {
            CheckboxValue::Unchecked
        }
    }
}

impl FromStr for CheckboxValue {
    type Err = InvalidText;

    /// Reads `checked` or `unchecked`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "checked" => Ok(CheckboxValue::Checked),
            "unchecked" => Ok(CheckboxValue::Unchecked),
            _ => Err(InvalidText::expected("`checked` or `unchecked`")),
        }
    }
}

/// The value of a form field.
///
/// The kinds of value are closed. A signature, a signing date, initials, a
/// consent and an attestation have no variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FillFieldValue {
    /// The text of a text field.
    Text(String),
    /// The state of a checkbox.
    Checkbox(CheckboxValue),
    /// The chosen option of a group of radio buttons.
    Radio(String),
    /// The chosen option of a list. Its `field_kind` is `choice`.
    Select(String),
    /// A date, as the form prints it.
    Date(NonEmptyText),
}

impl FillFieldValue {
    fn text(&self) -> Option<&str> {
        match self {
            FillFieldValue::Text(text)
            | FillFieldValue::Radio(text)
            | FillFieldValue::Select(text) => Some(text),
            FillFieldValue::Date(date) => Some(date.as_str()),
            FillFieldValue::Checkbox(_) => None,
        }
    }

    const fn kind(&self) -> &'static str {
        match self {
            FillFieldValue::Text(_) => "text",
            FillFieldValue::Checkbox(_) => "checkbox",
            FillFieldValue::Radio(_) => "radio",
            FillFieldValue::Select(_) => "choice",
            FillFieldValue::Date(_) => "date",
        }
    }
}

/// A checked edit of one form field.
///
/// This type cannot hold a field whose name or locator asks for a signature,
/// a consent or an attestation, or a value that is an electronic signature.
#[derive(Debug, Clone, PartialEq)]
pub struct FillField {
    at: Selection,
    value: FillFieldValue,
    field_name: Option<NonEmptyText>,
}

impl FillField {
    /// Returns the edit that sets the field at `at` to `value`.
    ///
    /// # Errors
    ///
    /// The field is for a person to answer, or the value is an electronic
    /// signature.
    pub fn new(
        at: Selection,
        value: FillFieldValue,
        field_name: Option<NonEmptyText>,
    ) -> Result<Self, ResolutionError> {
        let field = FillField {
            at,
            value,
            field_name,
        };
        field.check_attestation()?;
        Ok(field)
    }

    pub(super) fn check_attestation(&self) -> Result<(), ResolutionError> {
        super::check_text(&self.at.locator().to_string())?;
        if let Some(name) = &self.field_name {
            super::check_text(name.as_str())?;
        }
        if let Some(value) = self.value.text() {
            if attestation::is_signature_value(value) {
                return Err(ResolutionError::SignatureValue);
            }
            super::check_text(value)?;
        }
        Ok(())
    }

    /// Returns the field.
    pub const fn at(&self) -> &Selection {
        &self.at
    }

    /// Returns the value.
    pub const fn value(&self) -> &FillFieldValue {
        &self.value
    }
}

wire_enum! {
    /// The side of a block where a new block goes.
    pub enum InsertPosition {
        /// Before the block.
        Before => "before",
        /// After the block.
        After => "after",
    }
}

/// One edit of one part of one file.
#[derive(Debug, Clone, PartialEq)]
pub enum EditOp {
    /// Replaces a text.
    ReplaceText {
        /// The part that holds the text.
        at: Selection,
        /// The text to find.
        find: NonEmptyText,
        /// The new text.
        replace: String,
        /// The author, when the edit is a tracked change.
        track_changes: Option<TrackChanges>,
    },
    /// Sets one cell of a spreadsheet.
    SetCell {
        /// The cell.
        at: CellSelection,
        /// The new content.
        value: CellValue,
        /// The number format of the cell.
        number_format: Option<NonEmptyText>,
        /// The quantity that gave the value.
        quantity_id: Option<QuantityId>,
    },
    /// Sets one field of a form.
    FillField(FillField),
    /// Replaces one printed number.
    SetNumber {
        /// The part that holds the number.
        at: Selection,
        /// The quantity that gave the value.
        quantity_id: QuantityId,
        /// The number as the document prints it.
        old_raw_text: NonEmptyText,
        /// The new printed number.
        new_raw_text: NonEmptyText,
        /// The exact new value.
        value: Decimal,
        /// The unit of the value.
        unit: Unit,
    },
    /// Adds a block next to a block.
    InsertBlock {
        /// The block that is there.
        at: Selection,
        /// The side of the new block.
        position: InsertPosition,
        /// The new block.
        content: NonEmptyText,
        /// The format of the new block.
        format: Option<SourceBlockFormat>,
    },
    /// Replaces a block.
    ReplaceBlock {
        /// The block.
        at: Selection,
        /// The new content.
        content: String,
        /// The format of the new content.
        format: Option<SourceBlockFormat>,
    },
    /// Removes a block.
    DeleteBlock {
        /// The block.
        at: Selection,
    },
}

impl EditOp {
    /// Returns the part that the edit changes.
    pub const fn target(&self) -> &Selection {
        match self {
            EditOp::SetCell { at, .. } => at.selection(),
            EditOp::FillField(field) => &field.at,
            EditOp::ReplaceText { at, .. }
            | EditOp::SetNumber { at, .. }
            | EditOp::InsertBlock { at, .. }
            | EditOp::ReplaceBlock { at, .. }
            | EditOp::DeleteBlock { at } => at,
        }
    }

    pub(super) fn write_json(&self, w: &mut Writer) {
        let name = match self {
            EditOp::ReplaceText { .. } => "replace-text",
            EditOp::SetCell { .. } => "set-cell",
            EditOp::FillField(_) => "fill-field",
            EditOp::SetNumber { .. } => "set-number",
            EditOp::InsertBlock { .. } => "insert-block",
            EditOp::ReplaceBlock { .. } => "replace-block",
            EditOp::DeleteBlock { .. } => "delete-block",
        };
        w.str("op", name);
        w.begin_obj("at");
        self.target().write_json(w);
        w.end_obj();
        match self {
            EditOp::ReplaceText {
                find,
                replace,
                track_changes,
                ..
            } => {
                w.str("find", find.as_str());
                w.str("replace", replace);
                if let Some(change) = track_changes {
                    w.begin_obj("track_changes");
                    w.str("author", change.author.as_str());
                    if let Some(date) = &change.date {
                        w.str("date", date.as_str());
                    }
                    w.end_obj();
                }
            }
            EditOp::SetCell {
                value,
                number_format,
                quantity_id,
                ..
            } => {
                match value {
                    CellValue::Text(text) => {
                        w.str("value_type", "text");
                        w.str("value", text);
                    }
                    CellValue::Number(CellNumber(number)) => {
                        w.str("value_type", "number");
                        w.f64("value", *number);
                    }
                    CellValue::Bool(value) => {
                        w.str("value_type", "bool");
                        w.bool("value", *value);
                    }
                    CellValue::Formula(formula) => {
                        w.str("value_type", "formula");
                        w.str("value", formula.as_str());
                    }
                    CellValue::Empty => w.str("value_type", "empty"),
                }
                if let Some(fmt) = number_format {
                    w.str("number_format", fmt.as_str());
                }
                if let Some(id) = quantity_id {
                    w.str("quantity_id", id.as_str());
                }
            }
            EditOp::FillField(field) => {
                w.str("field_kind", field.value.kind());
                if let Some(name) = &field.field_name {
                    w.str("field_name", name.as_str());
                }
                match &field.value {
                    FillFieldValue::Checkbox(state) => {
                        w.bool("value", *state == CheckboxValue::Checked);
                    }
                    value => w.str("value", value.text().unwrap_or_default()),
                }
            }
            EditOp::SetNumber {
                quantity_id,
                old_raw_text,
                new_raw_text,
                value,
                unit,
                ..
            } => {
                w.str("quantity_id", quantity_id.as_str());
                w.str("old_raw_text", old_raw_text.as_str());
                w.str("new_raw_text", new_raw_text.as_str());
                value.write_fields(w, "amount_i128", "scale_pow10");
                w.begin_obj("unit");
                unit.write_json(w);
                w.end_obj();
            }
            EditOp::InsertBlock {
                position,
                content,
                format: source,
                ..
            } => {
                w.str("position", position.as_str());
                w.str("content", content.as_str());
                if let Some(source) = source {
                    w.str("format", source.as_str());
                }
            }
            EditOp::ReplaceBlock {
                content,
                format: source,
                ..
            } => {
                w.str("content", content);
                if let Some(source) = source {
                    w.str("format", source.as_str());
                }
            }
            EditOp::DeleteBlock { .. } => {}
        }
    }
}

impl From<FillField> for EditOp {
    fn from(field: FillField) -> Self {
        EditOp::FillField(field)
    }
}
