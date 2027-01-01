//! Column specifications of a [`Table`](crate::Table).

use std::fmt;
use std::ops::{Deref, DerefMut};
use std::{slice, vec};

use crate::ColSpec;
use crate::types::{copy_list, same_list};

/// The column specifications of a [`Table`](crate::Table).
///
/// Behaves like a `Vec<ColSpec>` for reading and mutation while tracking
/// whether relative widths were derived automatically from Markdown pipe-table
/// separator dashes. Structural equality ignores that provenance so a table
/// still compares equal after a Pandoc JSON round trip.
#[derive(Default)]
pub struct ColSpecs {
    specs: Vec<ColSpec>,
    automatic: bool,
}

impl ColSpecs {
    /// Creates explicit column specifications (`is_automatic() == false`).
    pub const fn new(specs: Vec<ColSpec>) -> Self {
        Self {
            specs,
            automatic: false,
        }
    }

    /// Creates column specifications whose widths were derived automatically
    /// from Markdown pipe-table separator dashes (`is_automatic() == true`).
    pub const fn automatic(specs: Vec<ColSpec>) -> Self {
        Self {
            specs,
            automatic: true,
        }
    }

    /// Returns `true` when the widths were derived automatically from Markdown
    /// pipe-table separator dashes and have not been modified since.
    pub const fn is_automatic(&self) -> bool {
        self.automatic
    }

    /// Returns the column specifications as a slice.
    pub fn as_slice(&self) -> &[ColSpec] {
        &self.specs
    }

    /// Unwraps the inner `Vec<ColSpec>`, discarding automatic-width provenance.
    pub fn into_vec(self) -> Vec<ColSpec> {
        self.specs
    }
}

impl Clone for ColSpecs {
    fn clone(&self) -> Self {
        Self {
            specs: copy_list(&self.specs),
            automatic: self.automatic,
        }
    }
}

impl fmt::Debug for ColSpecs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.specs.fmt(f)
    }
}

impl PartialEq for ColSpecs {
    fn eq(&self, other: &Self) -> bool {
        same_list(&self.specs, &other.specs)
    }
}

impl PartialEq<[ColSpec]> for ColSpecs {
    fn eq(&self, other: &[ColSpec]) -> bool {
        same_list(&self.specs, other)
    }
}

impl PartialEq<&[ColSpec]> for ColSpecs {
    fn eq(&self, other: &&[ColSpec]) -> bool {
        same_list(&self.specs, other)
    }
}

impl PartialEq<Vec<ColSpec>> for ColSpecs {
    fn eq(&self, other: &Vec<ColSpec>) -> bool {
        same_list(&self.specs, other)
    }
}

impl PartialEq<ColSpecs> for [ColSpec] {
    fn eq(&self, other: &ColSpecs) -> bool {
        same_list(self, &other.specs)
    }
}

impl PartialEq<ColSpecs> for &[ColSpec] {
    fn eq(&self, other: &ColSpecs) -> bool {
        same_list(self, &other.specs)
    }
}

impl PartialEq<ColSpecs> for Vec<ColSpec> {
    fn eq(&self, other: &ColSpecs) -> bool {
        same_list(self, &other.specs)
    }
}

impl<const N: usize> PartialEq<[ColSpec; N]> for ColSpecs {
    fn eq(&self, other: &[ColSpec; N]) -> bool {
        same_list(&self.specs, other)
    }
}

impl<const N: usize> PartialEq<ColSpecs> for [ColSpec; N] {
    fn eq(&self, other: &ColSpecs) -> bool {
        same_list(self, &other.specs)
    }
}

impl Deref for ColSpecs {
    type Target = Vec<ColSpec>;

    fn deref(&self) -> &Self::Target {
        &self.specs
    }
}

/// Any mutable access demotes automatic widths to explicit widths
/// (`is_automatic()` becomes `false`), even if the caller leaves every
/// specification unchanged.
impl DerefMut for ColSpecs {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.automatic = false;
        &mut self.specs
    }
}

impl AsRef<[ColSpec]> for ColSpecs {
    fn as_ref(&self) -> &[ColSpec] {
        &self.specs
    }
}

impl From<Vec<ColSpec>> for ColSpecs {
    fn from(specs: Vec<ColSpec>) -> Self {
        Self::new(specs)
    }
}

impl From<ColSpecs> for Vec<ColSpec> {
    fn from(specs: ColSpecs) -> Self {
        specs.specs
    }
}

impl FromIterator<ColSpec> for ColSpecs {
    fn from_iter<I: IntoIterator<Item = ColSpec>>(iter: I) -> Self {
        Self::new(iter.into_iter().collect())
    }
}

impl IntoIterator for ColSpecs {
    type Item = ColSpec;
    type IntoIter = vec::IntoIter<ColSpec>;

    fn into_iter(self) -> Self::IntoIter {
        self.specs.into_iter()
    }
}

impl<'a> IntoIterator for &'a ColSpecs {
    type Item = &'a ColSpec;
    type IntoIter = slice::Iter<'a, ColSpec>;

    fn into_iter(self) -> Self::IntoIter {
        self.specs.iter()
    }
}

/// Mutable iteration demotes automatic widths to explicit widths
/// (`is_automatic()` becomes `false`), even if no element is modified.
impl<'a> IntoIterator for &'a mut ColSpecs {
    type Item = &'a mut ColSpec;
    type IntoIter = slice::IterMut<'a, ColSpec>;

    fn into_iter(self) -> Self::IntoIter {
        self.automatic = false;
        self.specs.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Alignment, Block, ColWidth, Table};

    fn sample_specs(w0: f64, w1: f64) -> Vec<ColSpec> {
        vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(w0),
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidth(w1),
            },
        ]
    }

    #[test]
    fn provenance_follows_value_and_demotes_on_mutable_access() {
        let auto = ColSpecs::automatic(sample_specs(0.5, 0.5));
        let manual = ColSpecs::new(sample_specs(0.5, 0.5));
        assert!(auto.is_automatic());
        assert!(!manual.is_automatic());
        assert_eq!(auto, manual);
        assert_eq!(auto, sample_specs(0.5, 0.5));
        assert_eq!(auto, sample_specs(0.5, 0.5).as_slice());

        let cloned = auto.clone();
        assert!(cloned.is_automatic());

        let explicit_copy: ColSpecs = auto.to_vec().into();
        assert!(!explicit_copy.is_automatic());

        let mut same_write = auto.clone();
        same_write[0].width = ColWidth::ColWidth(0.5);
        assert!(!same_write.is_automatic());
        assert_eq!(same_write, auto);

        let mut iter_mut_untouched = auto.clone();
        for _ in &mut iter_mut_untouched {}
        assert!(!iter_mut_untouched.is_automatic());

        let mut auto_box = Box::new(Table {
            col_specs: auto.clone(),
            ..Table::default()
        });
        let mut manual_box = Box::new(Table {
            col_specs: manual.clone(),
            ..Table::default()
        });
        std::mem::swap(&mut *auto_box, &mut *manual_box);
        assert!(!auto_box.col_specs.is_automatic());
        assert!(manual_box.col_specs.is_automatic());

        let reboxed = Box::new(*manual_box);
        assert!(reboxed.col_specs.is_automatic());

        let mut overwritten = reboxed;
        *overwritten = Table {
            col_specs: manual.clone(),
            ..Table::default()
        };
        assert!(!overwritten.col_specs.is_automatic());

        let block_clone = Block::Table(Box::new(Table {
            col_specs: auto.clone(),
            ..Table::default()
        }))
        .clone();
        let Block::Table(cloned_table) = block_clone else {
            unreachable!()
        };
        assert!(cloned_table.col_specs.is_automatic());

        let explicit_struct = Table {
            col_specs: cloned_table.col_specs.to_vec().into(),
            ..Table::default()
        };
        assert!(!explicit_struct.col_specs.is_automatic());

        let auto_struct = Table {
            col_specs: cloned_table.col_specs.clone(),
            ..Table::default()
        };
        assert!(auto_struct.col_specs.is_automatic());
    }
}
