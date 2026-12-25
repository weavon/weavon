use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::{BYTES_PER_DEADLINE_CHECK, DEADLINE_STEPS, Parser, R, Stop};
use weavon_ast::{Inline, Text, join_text};
use weavon_core::shared::{PushCold as _, auto_identifier, text_from};
use weavon_core::{Context, Extension, Extensions};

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
        for (index, &count) in self.counts[..=level].iter().enumerate() {
            if index > 0 {
                number.push_cold('.');
            }
            let mut buf = [0u8; 20];
            let mut pos = buf.len();
            let mut value = count;
            loop {
                pos -= 1;
                buf[pos] = b'0' + (value % 10) as u8;
                value /= 10;
                if value == 0 {
                    break;
                }
            }
            if let Ok(s) = std::str::from_utf8(&buf[pos..]) {
                number.push_str(s);
            }
        }
        Some(number)
    }

    pub fn chapter(&self) -> u64 {
        if self.chapter_seen { self.counts[0] } else { 0 }
    }
}

/// The figures, the tables or the theorems that count together.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Series {
    Figure,
    Table,
    Theorem(Text),
}

/// The counts of each series in each chapter.
#[derive(Default)]
pub struct SeriesCounts {
    counts: HashMap<(u64, Series), u64>,
    added: Vec<((u64, Series), u64)>,
}

impl SeriesCounts {
    pub fn add(&mut self, chapter: u64, series: Series, number: u64) -> u64 {
        let key = (chapter, series);
        self.added.push((key.clone(), number));
        let count = self.counts.entry(key).or_default();
        *count += number;
        *count
    }

    fn truncate(&mut self, len: usize) {
        while self.added.len() > len
            && let Some((key, number)) = self.added.pop()
        {
            if let Some(count) = self.counts.get_mut(&key) {
                *count -= number;
            }
        }
    }
}

/// The identifiers in use, with the rules of
/// [`weavon_core::shared::IdentifierSet`]. A failed attempt gives its
/// identifiers back, which that set does not permit.
#[derive(Default)]
pub struct Identifiers {
    /// The next suffix of each identifier in use.
    next_suffix: HashMap<Text, usize>,
    added: Vec<Added>,
}

struct Added {
    id: Text,
    /// The base of `id` and the next suffix of that base before the use.
    suffix_before: Option<(Text, usize)>,
}

impl Identifiers {
    pub fn register(&mut self, id: &str) {
        let owned = text_from(id);
        if let Entry::Vacant(entry) = self.next_suffix.entry(owned.clone()) {
            entry.insert(1);
            self.added.push(Added {
                id: owned,
                suffix_before: None,
            });
        }
    }

    pub fn unique(&mut self, base: &str) -> Text {
        let base = text_from(if base.is_empty() { "section" } else { base });
        let Some(&before) = self.next_suffix.get(&base) else {
            return self.add(base, None);
        };
        let mut next = before;
        let id = loop {
            let id = text_from(&join_text!(base, "-", next));
            next += 1;
            if !self.next_suffix.contains_key(&id) {
                break id;
            }
        };
        self.next_suffix.insert(base.clone(), next);
        self.add(id, Some((base, before)))
    }

    fn add(&mut self, id: Text, suffix_before: Option<(Text, usize)>) -> Text {
        self.next_suffix.insert(id.clone(), 1);
        self.added.push(Added {
            id: id.clone(),
            suffix_before,
        });
        id
    }

    fn truncate(&mut self, len: usize) {
        while self.added.len() > len
            && let Some(last) = self.added.pop()
        {
            self.next_suffix.remove(&last.id);
            self.next_suffix.extend(last.suffix_before);
        }
    }
}

#[derive(Clone, Copy)]
pub struct NumberMark {
    sections: SectionCounter,
    notes: u64,
    counted: usize,
    labels: usize,
    identifiers: usize,
}

impl Parser<'_, '_> {
    pub fn number_mark(&self) -> NumberMark {
        NumberMark {
            sections: self.sections,
            notes: self.note_count,
            counted: self.series.added.len(),
            labels: self.section_numbers.len(),
            identifiers: self.identifiers.added.len(),
        }
    }

    /// Takes back the numbers and the identifiers of a failed attempt, as in
    /// Pandoc. Pandoc reads a cell two times and counts each time, and it also
    /// counts in an environment whose source text `raw_tex` keeps. In place of
    /// these reads, the attempt keeps all counts but the section numbers.
    pub fn restore_numbers(&mut self, mark: NumberMark) {
        self.sections = mark.sections;
        if self.cell_copies > 0 || self.raw_tex() {
            return;
        }
        self.note_count = mark.notes;
        self.section_numbers.truncate(mark.labels);
        self.identifiers.truncate(mark.identifiers);
        self.series.truncate(mark.counted);
    }
}

struct AsciiIdState {
    out: Text,
    gfm: bool,
    in_word: bool,
    pending_dash: bool,
    seen_letter: bool,
}

impl AsciiIdState {
    fn new(gfm: bool) -> Self {
        Self {
            out: Text::new(""),
            gfm,
            in_word: false,
            pending_dash: false,
            seen_letter: false,
        }
    }

    fn push_space(&mut self) {
        if self.gfm {
            self.out.push('-');
        } else if self.in_word {
            self.in_word = false;
            self.pending_dash = true;
        }
    }

    fn push_byte(&mut self, b: u8) {
        if self.gfm {
            match b {
                b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => self.out.push(char::from(b)),
                b'A'..=b'Z' => self.out.push(char::from(b | 0x20)),
                b' ' | b'\t'..=b'\r' => self.out.push('-'),
                _ => {}
            }
            return;
        }
        match b {
            b'a'..=b'z' | b'A'..=b'Z' => {
                if !self.in_word {
                    if self.pending_dash && self.seen_letter {
                        self.out.push('-');
                    }
                    self.pending_dash = false;
                    self.in_word = true;
                }
                self.seen_letter = true;
                self.out.push(char::from(b | 0x20));
            }
            b'0'..=b'9' | b'_' | b'-' | b'.' => {
                if !self.in_word {
                    if self.pending_dash && self.seen_letter {
                        self.out.push('-');
                    }
                    self.pending_dash = false;
                    self.in_word = true;
                }
                if self.seen_letter {
                    self.out.push(char::from(b));
                }
            }
            b' ' | b'\t'..=b'\r' => self.push_space(),
            _ => {}
        }
    }

    fn finish(self) -> Text {
        if self.gfm || self.seen_letter {
            self.out
        } else {
            Text::default()
        }
    }
}

fn is_small_flat_heading(inlines: &[Inline]) -> bool {
    const FAST_LIMIT: usize = 16_384;
    if inlines.len() > 256 {
        return false;
    }
    let mut est_bytes = 0usize;
    for inline in inlines {
        match inline {
            Inline::Str(s) | Inline::Math(_, s) => est_bytes += s.len(),
            Inline::Code(b) => est_bytes += b.1.len(),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => est_bytes += 1,
            Inline::RawInline(..) | Inline::Note(_) => {}
            _ => return false,
        }
        if est_bytes > FAST_LIMIT {
            return false;
        }
    }
    true
}

/// Deadline-checked wrapper over `weavon_core::shared::auto_identifier` for
/// arbitrarily large headings.
pub fn auto_identifier_checked(
    inlines: &[Inline],
    extensions: Extensions,
    context: &Context,
) -> R<Text> {
    if is_small_flat_heading(inlines) {
        return Ok(auto_identifier(inlines, extensions));
    }
    let gfm = extensions.contains(Extension::GfmAutoIdentifiers);
    let use_emoji = gfm || extensions.contains(Extension::AsciiIdentifiers);
    let mut state = AsciiIdState::new(gfm);
    let mut stack: Vec<&Inline> = inlines.iter().rev().collect();
    let mut nodes = 0usize;
    let mut bytes_seen = 0usize;
    while let Some(inline) = stack.pop() {
        nodes += 1;
        if nodes & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        let text: Option<&str> = match inline {
            Inline::Str(s) | Inline::Math(_, s) => Some(s.as_str()),
            Inline::Code(b) => Some(b.1.as_str()),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                state.push_space();
                None
            }
            Inline::RawInline(b) => {
                let (fmt, raw) = &**b;
                let t = raw.trim();
                if fmt.as_str().as_bytes().eq_ignore_ascii_case(b"html")
                    && (t.eq_ignore_ascii_case("<br>")
                        || t.eq_ignore_ascii_case("<br/>")
                        || t.eq_ignore_ascii_case("<br />"))
                {
                    state.push_space();
                }
                None
            }
            Inline::Note(_) => None,
            Inline::Span(b) => {
                let attr = &b.0;
                if use_emoji
                    && attr.id.is_empty()
                    && let [class] = attr.classes.as_slice()
                    && class == "emoji"
                    && let [(key, alias)] = attr.attributes.as_slice()
                    && key == "data-emoji"
                {
                    Some(alias.as_str())
                } else {
                    stack.extend(b.1.iter().rev());
                    None
                }
            }
            Inline::Quoted(_, c)
            | Inline::Emph(c)
            | Inline::Underline(c)
            | Inline::Strong(c)
            | Inline::Strikeout(c)
            | Inline::Superscript(c)
            | Inline::Subscript(c)
            | Inline::SmallCaps(c) => {
                stack.extend(c.iter().rev());
                None
            }
            Inline::Cite(b) => {
                stack.extend(b.1.iter().rev());
                None
            }
            Inline::Link(b) | Inline::Image(b) => {
                stack.extend(b.1.iter().rev());
                None
            }
        };
        if let Some(s) = text {
            for chunk in s.as_bytes().chunks(BYTES_PER_DEADLINE_CHECK) {
                bytes_seen += chunk.len();
                if bytes_seen >= BYTES_PER_DEADLINE_CHECK {
                    bytes_seen = 0;
                    if context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                }
                if !chunk.is_ascii() {
                    if context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                    return Ok(auto_identifier(inlines, extensions));
                }
                for &b in chunk {
                    state.push_byte(b);
                }
            }
        }
    }
    Ok(state.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::Attr;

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
    fn identifiers_have_the_rules_of_the_shared_set_and_can_be_taken_back() {
        let mut shared = weavon_core::shared::IdentifierSet::new();
        let mut identifiers = Identifiers::default();
        identifiers.register("a-2");
        shared.register("a-2");
        for (attempt, base) in ["a", "a", "a-1", "", "a", "é", "é", ""].iter().enumerate() {
            let before = identifiers.added.len();
            let first = [identifiers.unique(base), identifiers.unique("a")];
            identifiers.register("b");
            identifiers.truncate(before);
            assert_eq!([identifiers.unique(base), identifiers.unique("a")], first);
            identifiers.truncate(before);
            assert_eq!(identifiers.unique(base), shared.unique(base), "{attempt}");
        }
        assert_eq!(identifiers.unique("b"), "b");
    }

    #[test]
    fn large_auto_identifier_matches_core_on_ascii_and_gfm() {
        let ctx = Context::pure();
        let big = format!("3.14 Hello, World! {}", "a.b_c-1 ".repeat(3_000));
        let heading = vec![
            Inline::Str("  99. ".into()),
            Inline::Emph(vec![Inline::Str(big.into())]),
            Inline::Space,
            Inline::code(Attr::default(), "End_9".into()),
        ];
        for exts in [
            Extensions::default(),
            Extensions::from_list(&[Extension::GfmAutoIdentifiers]),
            Extensions::from_list(&[Extension::AsciiIdentifiers]),
            Extensions::from_list(&[Extension::GfmAutoIdentifiers, Extension::AsciiIdentifiers]),
        ] {
            let checked = auto_identifier_checked(&heading, exts, &ctx).expect("auto id");
            let direct = auto_identifier(&heading, exts);
            assert_eq!(checked, direct, "{exts:?}");
        }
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
