//! Units, quantities and exact length conversion.

use crate::facts::FactError;
use crate::wire::wire_enum;

const BYTES_PER_MEGABYTE: f64 = 1_048_576.0;

wire_enum! {
    /// The unit of a rule value or of a measurement.
    ///
    /// Each unit except [`Unit::Percent`] is in the closed vocabulary. `Percent` serves the
    /// extension check for ink coverage.
    Unit {
        /// Inches.
        Inch => "in",
        /// PostScript points, 72 to the inch.
        Point => "pt",
        /// Millimeters, 25.4 to the inch.
        Millimeter => "mm",
        /// Pixels.
        Pixel => "px",
        /// Dots per inch.
        Dpi => "dpi",
        /// Words.
        Words => "words",
        /// Pages.
        Pages => "pages",
        /// Lines of text.
        Lines => "lines",
        /// Printed copies.
        Copies => "copies",
        /// Pounds, the basis weight of paper.
        Pounds => "lb",
        /// Mebibytes.
        Megabytes => "mb",
        /// Characters per inch.
        Cpi => "cpi",
        /// A plain count.
        Count => "count",
        /// Percent.
        Percent => "percent",
        /// A feature that is present or absent.
        Bool => "bool",
        /// One token.
        EnumStr => "enum_str",
        /// A set of tokens.
        StringList => "string_list",
    }
}

impl Unit {
    /// Whether a number carries this unit.
    #[must_use]
    pub const fn is_numeric(self) -> bool {
        !matches!(self, Self::Bool | Self::EnumStr | Self::StringList)
    }

    pub(crate) const fn comparison_unit(self) -> Self {
        match self {
            Self::Inch | Self::Millimeter => Self::Point,
            other => other,
        }
    }

    const fn inch_ratio(self) -> Option<(f64, f64)> {
        match self {
            Self::Inch => Some((1.0, 1.0)),
            Self::Point => Some((1.0, 72.0)),
            Self::Millimeter => Some((5.0, 127.0)),
            _ => None,
        }
    }
}

/// A finite, nonnegative measurement. Counts are whole numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantity {
    value: f64,
    unit: Unit,
}

impl Quantity {
    /// Makes a quantity.
    ///
    /// # Errors
    ///
    /// Returns [`FactError::InvalidNumber`] for a negative or nonfinite value or a
    /// fractional count. Returns [`FactError::NotNumeric`] for a nonnumeric unit.
    pub fn new(value: f64, unit: Unit) -> Result<Self, FactError> {
        if !unit.is_numeric() {
            return Err(FactError::NotNumeric(unit));
        }
        let count = matches!(
            unit,
            Unit::Count | Unit::Words | Unit::Pages | Unit::Lines | Unit::Copies | Unit::Pixel
        );
        if !value.is_finite() || value < 0.0 || (count && value.fract() != 0.0) {
            return Err(FactError::InvalidNumber(value));
        }
        Ok(Self { value, unit })
    }

    /// Makes a file size from a byte count.
    #[must_use]
    pub fn from_bytes(bytes: u64) -> Self {
        let value = bytes as f64 / BYTES_PER_MEGABYTE;
        Self {
            value,
            unit: Unit::Megabytes,
        }
    }

    /// The number.
    #[must_use]
    pub const fn value(self) -> f64 {
        self.value
    }

    /// The unit.
    #[must_use]
    pub const fn unit(self) -> Unit {
        self.unit
    }

    /// The same quantity in a different unit, or `None` when the conversion is undefined or overflows.
    ///
    /// Lengths convert through integer ratios of the inch, so `0.125 in` is exactly `9 pt`.
    #[must_use]
    pub fn to(self, unit: Unit) -> Option<Self> {
        if self.unit == unit {
            return Some(self);
        }
        let (from_top, from_bottom) = self.unit.inch_ratio()?;
        let (to_top, to_bottom) = unit.inch_ratio()?;
        let factor = (from_top * to_bottom) / (from_bottom * to_top);
        Self::new(self.value * factor, unit).ok()
    }
}

impl std::fmt::Display for Quantity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rounded = if self.value < f64::MAX / 1000.0 {
            (self.value * 1000.0).round() / 1000.0
        } else {
            self.value
        };
        write!(f, "{rounded} {}", self.unit)
    }
}
