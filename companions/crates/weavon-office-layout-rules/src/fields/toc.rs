//! Tables of contents (`TOC`): which paragraphs they list, and at which level.

use super::Instruction;

/// The levels of the built-in headings and of a table of contents.
pub const LEVELS: usize = 9;

/// A paragraph that a table of contents can list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Candidate<'a> {
    /// The text of the paragraph, without its list number.
    pub text: &'a str,
    /// The name of the paragraph style (`w:name`), such as `heading 1`.
    pub style: &'a str,
    /// The outline level from 1 to 9 (`w:outlineLvl` plus one), or `None` for body text.
    pub outline: Option<usize>,
}

/// The switches of a `TOC` field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    /// The levels of the built-in headings to list (`\o "1-3"`).
    headings: Option<(usize, usize)>,
    /// Whether paragraphs with an outline level count (`\u`).
    outline: bool,
    /// Other styles with their levels (`\t "Title,1,Note,3"`), in lower case.
    styles: Vec<(String, usize)>,
    /// The levels without page numbers (`\n`).
    unnumbered: Option<(usize, usize)>,
    /// The sequence of a table of figures (`\c` or `\a`).
    sequence: Option<String>,
    /// Whether the table of figures leaves out the label and the number (`\a`).
    without_label: bool,
    /// The text between an entry and its page number (`\p`), when it is not a tab.
    separator: Option<String>,
}

impl Contents {
    /// Reads the switches. A field without `\o`, `\t`, `\u`, `\c` and `\a` lists the headings of
    /// all nine levels.
    ///
    /// `list_separator` is the character between the parts of `\t`. Windows sets it for each
    /// region: a comma for English, and a semicolon where the comma is the decimal point.
    #[must_use]
    pub fn new(field: &Instruction, list_separator: char) -> Self {
        let all = (1, LEVELS);
        let levels = |name| {
            field
                .has(name)
                .then(|| field.value(name).and_then(level_range).unwrap_or(all))
        };
        let mut styles = Vec::new();
        for switch in field.switches.iter().filter(|switch| switch.name == 't') {
            let Some(value) = &switch.value else { continue };
            let mut names = value.split(list_separator);
            while let Some(name) = names.next() {
                let level = names.next().and_then(|level| level.trim().parse().ok());
                if let Some(level) = level.filter(|level| (1..=LEVELS).contains(level)) {
                    styles.push((name.trim().to_lowercase(), level));
                }
            }
        }
        let plain = !['o', 't', 'u', 'c', 'a']
            .into_iter()
            .any(|name| field.has(name));
        Self {
            headings: if plain { Some(all) } else { levels('o') },
            outline: field.has('u'),
            styles,
            unnumbered: levels('n'),
            sequence: field.value('c').or(field.value('a')).map(str::to_lowercase),
            without_label: field.has('a'),
            separator: field.value('p').map(str::to_owned),
        }
    }

    /// The level at which the table lists a paragraph, or `None` when it does not. An empty
    /// paragraph is never listed.
    ///
    /// The style decides first: a style of `\t`, then a built-in heading of `\o`. With `\u`,
    /// the outline level of any other paragraph counts, in the range of `\o`.
    #[must_use]
    pub fn level(&self, paragraph: &Candidate<'_>) -> Option<usize> {
        if paragraph.text.trim().is_empty() || self.sequence.is_some() {
            return None;
        }
        let style = paragraph.style.to_lowercase();
        let own = self.styles.iter().find(|(name, _)| *name == style);
        if let Some((_, level)) = own {
            return Some(*level);
        }
        let within = |range: Option<(usize, usize)>, level: &usize| {
            range.is_some_and(|(first, last)| (first..=last).contains(level))
        };
        let heading = style
            .strip_prefix("heading ")
            .and_then(|level| level.parse().ok())
            .filter(|level| (1..=LEVELS).contains(level));
        if let Some(level) = heading {
            return Some(level).filter(|level| within(self.headings, level));
        }
        let range = self.headings.unwrap_or((1, LEVELS));
        paragraph
            .outline
            .filter(|level| self.outline && within(Some(range), level))
    }

    /// The sequence whose captions a table of figures lists, in lower case, and whether the
    /// entries leave out the label and the number.
    #[must_use]
    pub fn sequence(&self) -> Option<(&str, bool)> {
        self.sequence
            .as_deref()
            .map(|name| (name, self.without_label))
    }

    /// Whether the entries of `level` have a page number.
    #[must_use]
    pub fn has_page_number(&self, level: usize) -> bool {
        self.unnumbered
            .is_none_or(|(first, last)| !(first..=last).contains(&level))
    }

    /// The text of an entry with its page number. `number` is the list number of the paragraph,
    /// which a tab separates from the text.
    #[must_use]
    pub fn entry(&self, level: usize, number: &str, text: &str, page: &str) -> String {
        let mut out = String::with_capacity(number.len() + text.len() + page.len() + 2);
        if !number.is_empty() {
            out.push_str(number);
            out.push('\t');
        }
        out.push_str(text.trim());
        if self.has_page_number(level) {
            out.push_str(self.separator.as_deref().unwrap_or("\t"));
            out.push_str(page);
        }
        out
    }

    /// The name of the paragraph style of the entries of `level`.
    #[must_use]
    pub fn entry_style(&self, level: usize) -> String {
        if self.sequence.is_some() {
            "table of figures".to_owned()
        } else {
            format!("toc {level}")
        }
    }
}

/// `1-3`, or one level.
fn level_range(text: &str) -> Option<(usize, usize)> {
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    let first = first.trim().parse().ok()?;
    let last = last.trim().parse().ok()?;
    (first <= last).then_some((first, last))
}
