use std::collections::BTreeSet;

use super::arithmetic::Measured;
use super::period::Period;
use crate::decimal::Decimal;
use crate::json::Writer;
use crate::names::{FormulaText, NonEmptyText, QuantityId, wire_enum};
use crate::rational::Rational;
use crate::selection::Selection;
use crate::text::{has, split_words};
use crate::unit::Unit;

wire_enum! {
    /// Whether the numbers of a column add up.
    #[derive(Default)]
    pub enum ColumnAdditivity {
        /// Levels that add up, for example dollars.
        Additive => "additive",
        /// Ratios.
        Ratio => "ratio",
        /// Changes in percent.
        PercentChange => "percent_change",
        /// Index numbers.
        Index => "index",
        /// Numbers that do not add up for a different cause.
        NonAdditive => "non_additive",
        /// The document does not say. No unweighted sum uses such a column.
        #[default]
        Unknown => "unknown",
    }
}

wire_enum! {
    /// The part of the document that states the scale of a number.
    pub enum ScaleSource {
        /// The cell or the text itself, for example `$1.23 billion`.
        Cell => "cell",
        /// The header of the column.
        ColumnHeader => "column_header",
        /// The header of the table.
        TableHeader => "table_header",
        /// The header of the section.
        SectionHeader => "section_header",
        /// No part states it.
        DocumentDefault => "document_default",
    }
}

wire_enum! {
    /// How the document rounds the numbers that it prints.
    pub enum RoundingMode {
        /// Halves round to the even digit.
        HalfEven => "half_even",
        /// Halves round away from zero.
        HalfAwayFromZero => "half_away_from_zero",
        /// The digits after the last one are cut.
        Truncate => "truncate",
        /// The document does not say.
        Unknown => "unknown",
    }
}

wire_enum! {
    /// How the document prints a negative number.
    pub enum SignConvention {
        /// With a sign, or the number is positive.
        ExplicitSign => "explicit_sign",
        /// In parentheses, for example `(1,234)`.
        AccountingParens => "accounting_parens",
        /// With no sign, as an amount that the label subtracts.
        UnsignedContra => "unsigned_contra",
        /// With a `DR` or `CR` after the number.
        DebitCreditSuffix => "debit_credit_suffix",
    }
}

wire_enum! {
    /// The kind of the place that a number comes from.
    pub enum SourceKind {
        /// A value in a workbook.
        XlsxValue => "xlsx_value",
        /// The last saved result of a formula. It can be out of date.
        XlsxFormulaCached => "xlsx_formula_cached",
        /// The result of a formula that was calculated again.
        XlsxFormulaEvaluated => "xlsx_formula_evaluated",
        /// A cell of a printed table.
        TableCell => "table_cell",
        /// A number in a sentence.
        ProseInline => "prose_inline",
        /// A label of a chart.
        ChartLabel => "chart_label",
        /// A headline number.
        HeaderOrKpi => "header_or_kpi",
    }
}

impl SourceKind {
    const fn is_printed(self) -> bool {
        matches!(
            self,
            SourceKind::TableCell
                | SourceKind::ProseInline
                | SourceKind::ChartLabel
                | SourceKind::HeaderOrKpi
        )
    }
}

/// The digits that the document shows, and the scale that they have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisplayRounding {
    shown_decimals: u8,
    header_scale_pow10: i8,
    scale_source: ScaleSource,
    mode: RoundingMode,
}

impl DisplayRounding {
    /// Returns the display of a number with `shown_decimals` digits after the
    /// point, in units of `10^header_scale_pow10`. Returns `None` when there
    /// are more than 30 digits or the scale is not from -30 to 30.
    pub fn new(
        shown_decimals: u8,
        header_scale_pow10: i8,
        scale_source: ScaleSource,
        mode: RoundingMode,
    ) -> Option<Self> {
        let valid = shown_decimals <= 30 && (-30..=30).contains(&header_scale_pow10);
        valid.then_some(DisplayRounding {
            shown_decimals,
            header_scale_pow10,
            scale_source,
            mode,
        })
    }

    /// Returns the scale that the header states.
    pub const fn header_scale_pow10(self) -> i8 {
        self.header_scale_pow10
    }

    fn last_digit_pow10(self) -> i32 {
        i32::from(self.header_scale_pow10) - i32::from(self.shown_decimals)
    }

    pub(super) const fn is_truncated(self) -> bool {
        matches!(self.mode, RoundingMode::Truncate)
    }

    fn max_error(self) -> Option<Rational> {
        if self.is_truncated() {
            return Rational::scaled(1, self.last_digit_pow10());
        }
        Rational::scaled(5, self.last_digit_pow10() - 1)
    }

    fn write_json(self, w: &mut Writer) {
        w.i64("shown_decimals", i64::from(self.shown_decimals));
        w.i64("header_scale_pow10", i64::from(self.header_scale_pow10));
        w.str("scale_source", self.scale_source.as_str());
        w.str("rounding_mode", self.mode.as_str());
    }
}

/// The labels that lead to a number.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LabelPath {
    /// The name of the sheet or the table, or `prose`.
    pub sheet_or_table: NonEmptyText,
    /// The labels of the row, from the outer to the inner one.
    pub row_path: Vec<NonEmptyText>,
    /// The labels of the column, from the outer to the inner one.
    pub col_path: Vec<NonEmptyText>,
    /// The position among rows that have the same labels.
    pub occurrence_index: Option<u32>,
}

impl LabelPath {
    pub(super) fn has_same_labels(&self, other: &Self) -> bool {
        let is_labelled = !(self.row_path.is_empty() && self.col_path.is_empty());
        is_labelled
            && self.sheet_or_table == other.sheet_or_table
            && self.row_path == other.row_path
            && self.col_path == other.col_path
    }

    fn write_json(&self, w: &mut Writer) {
        w.str("sheet_or_table", self.sheet_or_table.as_str());
        w.begin_arr("row_path");
        for label in &self.row_path {
            w.arr_display(label);
        }
        w.end_arr();
        w.begin_arr("col_path");
        for label in &self.col_path {
            w.arr_display(label);
        }
        w.end_arr();
        if let Some(index) = self.occurrence_index {
            w.i64("occurrence_index", i64::from(index));
        }
    }
}

pub(super) fn ends_in_total(path: &[NonEmptyText]) -> bool {
    const TOTAL: &str = "^ grand? total\n^ subtotal\n^ sub total\n^ sum";
    const TOTAL_CJK: &str = "合计 总计 小计 合計 総計 小計 합계 총계 소계";
    path.last().is_some_and(|label| {
        let label = label.as_str().trim();
        has(TOTAL, &split_words(label)) || TOTAL_CJK.split(' ').any(|word| label.starts_with(word))
    })
}

/// One number of a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Quantity {
    /// The name of the quantity in the graph.
    pub id: QuantityId,
    /// The place of the number.
    pub selection: Selection,
    /// The number as the document prints it.
    pub raw_text: NonEmptyText,
    /// The exact value, with the scale of the header.
    pub value: Decimal,
    /// The unit.
    pub unit: Unit,
    /// Whether the numbers of the column add up.
    pub column_additivity: ColumnAdditivity,
    /// The digits that the document shows.
    pub display_rounding: DisplayRounding,
    /// How the document prints a negative number.
    pub sign_convention: SignConvention,
    /// The labels that lead to the number.
    pub label_path: LabelPath,
    /// The time that the number is about.
    pub period: Period,
    /// The kind of the place.
    pub source_kind: SourceKind,
    /// The formula of the cell.
    pub formula_raw: Option<FormulaText>,
    /// Words that limit the meaning, for example `non-GAAP`.
    pub qualifiers: BTreeSet<NonEmptyText>,
}

impl Quantity {
    /// A workbook can store more digits than it shows.
    pub(super) fn agrees_with_display(&self) -> bool {
        if !self.source_kind.is_printed() {
            return true;
        }
        let hidden = self.display_rounding.last_digit_pow10() - self.value.scale_pow10();
        let significand = self.value.significand();
        match u32::try_from(hidden) {
            Err(_) => true,
            Ok(hidden) => 10_i128
                .checked_pow(hidden)
                .map_or(significand == 0, |factor| significand % factor == 0),
        }
    }

    pub(super) fn measured(&self) -> Option<Measured> {
        Some(Measured {
            value: self.value.rational()?,
            max_error: self.display_rounding.max_error()?,
        })
    }

    pub(super) fn write_json(&self, w: &mut Writer) {
        w.str("id", self.id.as_str());
        w.begin_obj("selection");
        self.selection.write_json(w);
        w.end_obj();
        w.str("raw_text", self.raw_text.as_str());
        self.value.write_fields(w, "amount_i128", "scale_pow10");
        w.begin_obj("unit");
        self.unit.write_json(w);
        w.end_obj();
        w.str("column_additivity", self.column_additivity.as_str());
        w.begin_obj("display_rounding");
        self.display_rounding.write_json(w);
        w.end_obj();
        w.str("sign_convention", self.sign_convention.as_str());
        w.begin_obj("label_path");
        self.label_path.write_json(w);
        w.end_obj();
        w.begin_obj("period");
        self.period.write_json(w);
        w.end_obj();
        w.str("source_kind", self.source_kind.as_str());
        if let Some(formula_raw) = &self.formula_raw {
            w.str("formula_raw", formula_raw.as_str());
        }
        if !self.qualifiers.is_empty() {
            w.begin_arr("qualifiers");
            for q in &self.qualifiers {
                w.arr_display(q);
            }
            w.end_arr();
        }
    }
}
