//! The result of a check of a file.

use weavon_plugin_kit::doc::copy;
use weavon_plugin_sdk::fueled;

use crate::page::{UNITS_PER_BYTE, text_units};

/// The result level of a [`Finding`]. The order is from the least to the most
/// serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// The check passes.
    Passed,
    /// The plugin did not do the check, and the text gives the reason.
    NotChecked,
    /// The file is usable, but a person must look at the item.
    Warning,
    /// The file breaks a rule of its format, or a digest does not match.
    Error,
}

impl Level {
    /// The word for the level in the output.
    pub const fn name(self) -> &'static str {
        match self {
            Level::Passed => "Passed",
            Level::NotChecked => "Not checked",
            Level::Warning => "Warning",
            Level::Error => "Error",
        }
    }
}

/// One result of a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// How serious the result is.
    pub level: Level,
    /// The document, file, or element that the check reads.
    pub item: String,
    /// The result in one sentence.
    pub text: String,
}

/// The results of the checks of one file, in the order of the checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    list: Vec<Finding>,
    counts: [usize; 4],
    /// The number of bytes of the texts in `list`.
    bytes: usize,
}

/// The largest number of findings that [`Findings`] keeps. A later finding
/// changes only the counts.
pub const MAX_FINDINGS: usize = 500;

/// The number of bytes of findings after which [`Findings`] keeps no other finding. Many
/// findings can have the same long item.
pub const MAX_FINDING_BYTES: usize = 1 << 20;

/// The measured fuel to make [`MAX_FINDINGS`] findings.
pub(crate) const UNITS_OF_FINDINGS: u64 = 2_000_000;

impl Findings {
    /// Adds a finding. The list does not keep a finding with
    /// [`Level::Passed`].
    pub fn add(&mut self, level: Level, item: impl AsRef<str>, text: impl AsRef<str>) {
        self.counts[level as usize] += 1;
        let has_space = self.list.len() < MAX_FINDINGS && self.bytes < MAX_FINDING_BYTES;
        if level != Level::Passed && has_space {
            let (item, text) = (copy(item.as_ref()), copy(text.as_ref()));
            self.bytes += item.len() + text.len();
            self.list.push(Finding { level, item, text });
        }
    }

    /// Adds a finding with [`Level::Error`].
    pub fn error(&mut self, item: impl AsRef<str>, text: impl AsRef<str>) {
        self.add(Level::Error, item, text);
    }

    /// Adds a finding with [`Level::Warning`].
    pub fn warning(&mut self, item: impl AsRef<str>, text: impl AsRef<str>) {
        self.add(Level::Warning, item, text);
    }

    /// The measured fuel to write the findings.
    pub(crate) fn units(&self) -> u64 {
        const UNITS_PER_FINDING: u64 = 6_000;
        let units = fueled(&self.list).map(|finding| {
            let text = finding.text.len() as u64 * UNITS_PER_BYTE;
            UNITS_PER_FINDING + text_units(&finding.item) + text
        });
        units.sum()
    }

    /// The findings that the list keeps.
    pub fn list(&self) -> &[Finding] {
        &self.list
    }

    /// The number of findings with the level `level`.
    pub fn count(&self, level: Level) -> usize {
        self.counts[level as usize]
    }

    /// The number of findings above [`MAX_FINDINGS`] or [`MAX_FINDING_BYTES`], which the
    /// list does not keep.
    pub fn dropped(&self) -> usize {
        let all = self.counts.iter().sum::<usize>();
        all - self.count(Level::Passed) - self.list.len()
    }

    /// The most serious level, or `None` when no check ran.
    pub fn worst(&self) -> Option<Level> {
        [
            Level::Error,
            Level::Warning,
            Level::NotChecked,
            Level::Passed,
        ]
        .into_iter()
        .find(|level| self.count(*level) > 0)
    }
}
