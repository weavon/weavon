//! The requests for field results and tables of contents.

use std::collections::HashMap;

use weavon_office_layout_rules::fields::picture::DateTime;
use weavon_office_layout_rules::fields::toc::{Candidate, Contents};
use weavon_office_layout_rules::fields::{
    Bookmark, DateKind, FieldSource, Instruction, Sequences, StyledText, evaluate, style_ref,
};
use weavon_office_layout_rules::numbers::NumberFormat;

use super::args::int;

/// The facts of a document, from `set name value …` lines.
#[derive(Default)]
struct Facts {
    page: Option<(i64, NumberFormat)>,
    numbers: HashMap<String, i64>,
    bookmarks: HashMap<String, [String; 5]>,
    styles: HashMap<(String, bool), [String; 3]>,
    dates: HashMap<String, DateTime>,
}

impl FieldSource for Facts {
    fn page(&self) -> Option<(i64, NumberFormat)> {
        self.page
    }

    fn page_count(&self) -> Option<i64> {
        self.numbers.get("pages").copied()
    }

    fn section(&self) -> Option<i64> {
        self.numbers.get("section").copied()
    }

    fn section_page_count(&self) -> Option<i64> {
        self.numbers.get("sectionpages").copied()
    }

    fn bookmark(&self, name: &str) -> Option<Bookmark<'_>> {
        let [text, page, number, above, same_page] = self.bookmarks.get(name)?;
        Some(Bookmark {
            text,
            page,
            number,
            above: above == "1",
            same_page: same_page == "1",
        })
    }

    fn styled_paragraph(&self, style: &str, last: bool) -> Option<Bookmark<'_>> {
        let [text, number, above] = self.styles.get(&(style.to_lowercase(), last))?;
        Some(Bookmark {
            text,
            number,
            above: above == "1",
            ..Bookmark::default()
        })
    }

    fn date(&self, kind: DateKind) -> Option<DateTime> {
        let name = match kind {
            DateKind::Now => "now",
            DateKind::Created => "created",
            DateKind::Saved => "saved",
            DateKind::Printed => "printed",
        };
        self.dates.get(name).copied()
    }
}

/// `2024-05-01T09:30:00`.
fn date(text: &str) -> DateTime {
    let mut parts = text
        .split(|letter: char| !letter.is_ascii_digit())
        .map(|part| part.parse::<i64>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let year = next();
    let mut small = || u8::try_from(next()).unwrap_or(0);
    DateTime {
        year,
        month: small(),
        day: small(),
        hour: small(),
        minute: small(),
        second: small(),
    }
}

/// `fields`, then `set` lines with the facts, `heading level` lines and `code text` lines up to
/// an `end` line. The answer has the result of each code, or `?`.
pub(crate) fn fields<'a>(lines: &mut impl Iterator<Item = &'a str>) -> String {
    let mut facts = Facts::default();
    let mut sequences = Sequences::default();
    let mut results = Vec::new();
    for line in lines.take_while(|line| *line != "end") {
        let f: Vec<&str> = line.split('\t').collect();
        let text = |index: usize| f.get(index).copied().unwrap_or_default().to_owned();
        match (f.first().copied(), f.get(1).copied()) {
            (Some("set"), Some("page")) => {
                let format = NumberFormat::from_name(&text(3)).unwrap_or_default();
                facts.page = Some((int(f.get(2)), format));
            }
            (Some("set"), Some("bookmark")) => {
                let mark = [text(3), text(4), text(5), text(6), text(7)];
                facts.bookmarks.insert(text(2), mark);
            }
            (Some("set"), Some("style")) => {
                let key = (text(2).to_lowercase(), text(3) == "1");
                facts.styles.insert(key, [text(4), text(5), text(6)]);
            }
            (Some("set"), Some("date")) => {
                facts.dates.insert(text(2), date(&text(3)));
            }
            (Some("set"), Some(name)) => {
                facts.numbers.insert(name.to_owned(), int(f.get(2)));
            }
            (Some("heading"), _) => {
                sequences.pass_heading(usize::try_from(int(f.get(1))).unwrap_or(1));
            }
            (Some("code"), Some(code)) => {
                let result = Instruction::parse(code)
                    .and_then(|field| evaluate(&field, &facts, &mut sequences));
                results.push(result.unwrap_or_else(|| "?".to_owned()));
            }
            _ => {}
        }
    }
    results.join("\t")
}

/// `toc code separator`, then `paragraph style outline-level text` lines up to an `end` line.
/// The answer has the level of each paragraph, or `-`, with `n` for an entry without a page
/// number.
pub(crate) fn toc<'a>(fields: &[&str], lines: &mut impl Iterator<Item = &'a str>) -> String {
    let field = Instruction::parse(fields.get(1).copied().unwrap_or_default());
    let separator = fields.get(2).and_then(|text| text.chars().next());
    let contents = Contents::new(&field.unwrap_or_default(), separator.unwrap_or(','));
    let levels: Vec<String> = lines
        .take_while(|line| *line != "end")
        .map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            let level = contents.level(&Candidate {
                style: f.get(1).copied().unwrap_or_default(),
                outline: f.get(2).and_then(|level| level.parse().ok()),
                text: f.get(3).copied().unwrap_or_default(),
            });
            match level {
                Some(level) if contents.has_page_number(level) => level.to_string(),
                Some(level) => format!("{level}n"),
                None => "-".to_owned(),
            }
        })
        .collect();
    levels.join("\t")
}

/// `styleref page last`, then `paragraph page text` lines up to an `end` line.
pub(crate) fn styleref<'a>(fields: &[&str], lines: &mut impl Iterator<Item = &'a str>) -> String {
    let paragraphs: Vec<StyledText> = lines
        .take_while(|line| *line != "end")
        .map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            StyledText {
                page: usize::try_from(int(f.get(1))).unwrap_or(0),
                text: f.get(2).copied().unwrap_or_default(),
            }
        })
        .collect();
    let page = usize::try_from(int(fields.get(1))).unwrap_or(0);
    style_ref(&paragraphs, page, int(fields.get(2)) == 1)
        .unwrap_or("?")
        .to_owned()
}
