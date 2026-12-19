use std::fmt::Write as _;

use weavon_ast::Text;
use weavon_core::shared::PushCold as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionUnit {
    Part,
    Chapter,
    Section,
    Subsection,
    Subsubsection,
    Paragraph,
    Subparagraph,
}

impl SectionUnit {
    pub const NAMES: [(&'static str, Self); 7] = [
        ("part", Self::Part),
        ("chapter", Self::Chapter),
        ("section", Self::Section),
        ("subsection", Self::Subsection),
        ("subsubsection", Self::Subsubsection),
        ("paragraph", Self::Paragraph),
        ("subparagraph", Self::Subparagraph),
    ];

    #[inline]
    pub fn from_name(name: &str) -> Option<Self> {
        if !matches!(name.as_bytes().first(), Some(b'p' | b'c' | b's')) {
            return None;
        }
        Self::NAMES
            .iter()
            .find_map(|&(known, unit)| (known == name).then_some(unit))
    }

    pub fn header_level(self) -> i64 {
        match self {
            Self::Part => -1,
            Self::Chapter => 0,
            Self::Section => 1,
            Self::Subsection => 2,
            Self::Subsubsection => 3,
            Self::Paragraph => 4,
            Self::Subparagraph => 5,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sectioning {
    pub unit: SectionUnit,
    pub star: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SectionCounter {
    counts: [u64; 6],
    chapter_seen: bool,
}

impl SectionCounter {
    pub fn count(&mut self, section: Sectioning) -> Option<Text> {
        if section.unit == SectionUnit::Chapter {
            self.chapter_seen = true;
        }
        if section.star {
            return None;
        }
        let depth = match section.unit {
            SectionUnit::Part => {
                self.counts = [0; 6];
                return Some(Text::default());
            }
            SectionUnit::Chapter => 0,
            SectionUnit::Section => 1,
            SectionUnit::Subsection => 2,
            SectionUnit::Subsubsection => 3,
            SectionUnit::Paragraph => 4,
            SectionUnit::Subparagraph => 5,
        };
        let level = (depth + usize::from(self.chapter_seen)).saturating_sub(1);
        self.counts[level] = self.counts[level].saturating_add(1);
        self.counts[level + 1..].fill(0);
        let mut number = Text::with_capacity(4 * (level + 1));
        for (index, count) in self.counts[..=level].iter().enumerate() {
            if index > 0 {
                number.push_cold('.');
            }
            let _ = write!(number, "{count}");
        }
        Some(number)
    }

    pub fn chapter(&self) -> u64 {
        if self.chapter_seen { self.counts[0] } else { 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatKind {
    Figure,
    Table,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FloatKey {
    pub chapter: u64,
    pub kind: FloatKind,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(counter: &mut SectionCounter, name: &str, star: bool) -> Option<Text> {
        let unit = SectionUnit::from_name(name).expect("a sectioning command");
        counter.count(Sectioning { unit, star })
    }

    fn plain(names: &[&str]) -> Vec<String> {
        let mut counter = SectionCounter::default();
        names
            .iter()
            .map(|name| {
                let number = count(&mut counter, name, false);
                number.as_deref().unwrap_or_default().to_owned()
            })
            .collect()
    }

    #[test]
    fn a_section_moves_down_one_level_after_the_first_chapter() {
        assert_eq!(plain(&["section", "section", "chapter"]), ["1", "2", "3"]);
        assert_eq!(
            plain(&["section", "subsection", "chapter", "subsection"]),
            ["1", "1.1", "2", "2.0.1"]
        );
        assert_eq!(plain(&["subsection", "section"]), ["0.1", "1"]);
        assert_eq!(plain(&["paragraph", "section"]), ["0.0.0.1", "1"]);
        assert_eq!(plain(&["section", "subparagraph"]), ["1", "1.0.0.0.1"]);
        assert_eq!(plain(&["chapter", "subparagraph"]), ["1", "1.0.0.0.0.1"]);
    }

    #[test]
    fn a_part_resets_each_counter_and_has_an_empty_number() {
        assert_eq!(plain(&["part", "section", "section"]), ["", "1", "2"]);
        assert_eq!(
            plain(&["section", "chapter", "section", "part", "section"]),
            ["1", "2", "2.1", "", "0.1"]
        );
        assert_eq!(plain(&["chapter", "part", "chapter"]), ["1", "", "1"]);
    }

    #[test]
    fn a_starred_command_keeps_the_counters_and_a_starred_chapter_moves_sections_down() {
        let mut counter = SectionCounter::default();
        assert_eq!(count(&mut counter, "section", false).as_deref(), Some("1"));
        assert_eq!(count(&mut counter, "part", true), None);
        assert_eq!(count(&mut counter, "chapter", true), None);
        assert_eq!(
            count(&mut counter, "subsection", false).as_deref(),
            Some("1.0.1")
        );
    }

    #[test]
    fn the_chapter_number_is_zero_before_a_chapter_and_after_a_part() {
        let mut counter = SectionCounter::default();
        count(&mut counter, "section", false);
        assert_eq!(counter.chapter(), 0);
        count(&mut counter, "chapter", false);
        assert_eq!(counter.chapter(), 2);
        count(&mut counter, "part", false);
        assert_eq!(counter.chapter(), 0);
    }
}
