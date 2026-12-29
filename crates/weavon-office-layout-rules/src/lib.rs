//! The layout rules of Microsoft Word.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

pub mod drawing_wrap;
pub mod fields;
pub mod numbers;
pub mod sections_headers;
pub mod table_layout;
pub mod tabs_lists;
pub mod units;

/// The compatibility mode of a document (`w:compatSetting w:name="compatibilityMode"`).
///
/// The value is the version of Word that the layout follows: 12 for Word 2007, 14 for Word 2010
/// and 15 for Word 2013 and later. A document without the setting is in mode 12.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompatMode(pub u8);

impl CompatMode {
    /// Word 2007, and each document without a compatibility mode.
    pub const WORD_2007: Self = Self(12);
    /// Word 2010.
    pub const WORD_2010: Self = Self(14);
    /// Word 2013 and all later versions.
    pub const WORD_2013: Self = Self(15);

    /// Whether the outer lines of a table line up with the text column. Before Word 2013, the
    /// text of the outer cells does.
    #[must_use]
    pub fn aligns_table_borders(self) -> bool {
        self >= Self::WORD_2013
    }

    /// Whether a drawing that follows its paragraph stays between the top and the bottom of the
    /// text area. Before Word 2013, it stays on the page.
    #[must_use]
    pub fn keeps_drawings_in_body(self) -> bool {
        self >= Self::WORD_2013
    }
}

impl Default for CompatMode {
    fn default() -> Self {
        Self::WORD_2007
    }
}
