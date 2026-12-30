//! Fields: the field code (`w:instrText`), and the text that Word shows for it.
//!
//! [`Instruction::parse`] reads a field code, and [`evaluate`] gives its result from a
//! [`FieldSource`], which holds what the fields read from the document. The rules for tables of
//! contents are in [`toc`], and those for pictures of dates and numbers in [`picture`].
//!
//! The caller puts the result of a nested field into the code of the outer field, inside
//! quotation marks when it has spaces.

pub mod picture;
pub mod toc;

use crate::numbers::NumberFormat;
use picture::DateTime;

/// A switch of a field code, such as `\o "1-3"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Switch {
    /// The character after the backslash, in lower case.
    pub name: char,
    /// The value, for a switch that takes one.
    pub value: Option<String>,
}

/// A field code in its parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Instruction {
    /// The name of the field in upper case, such as `PAGEREF`.
    pub name: String,
    /// The arguments in order, without quotation marks.
    pub arguments: Vec<String>,
    /// The switches in order.
    pub switches: Vec<Switch>,
}

enum Token {
    Text(String),
    Switch(char),
}

/// Splits a field code. Text in quotation marks is one part, and a backslash in it protects
/// the next quotation mark or backslash. Word also takes curly quotation marks.
fn tokens(code: &str) -> Vec<Token> {
    let is_quote = |letter: char| matches!(letter, '"' | '\u{201c}' | '\u{201d}');
    let mut out = Vec::new();
    let mut letters = code.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter.is_whitespace() {
            continue;
        }
        if letter == '\\'
            && let Some(name) = letters.next_if(|next| !next.is_whitespace() && *next != '\\')
        {
            out.push(Token::Switch(name.to_ascii_lowercase()));
            continue;
        }
        let mut text = String::new();
        if is_quote(letter) {
            while let Some(letter) = letters.next() {
                if is_quote(letter) {
                    break;
                }
                let protected = (letter == '\\')
                    .then(|| letters.next_if(|next| is_quote(*next) || *next == '\\'))
                    .flatten();
                text.push(protected.unwrap_or(letter));
            }
        } else {
            text.push(letter);
            while let Some(letter) =
                letters.next_if(|next| !next.is_whitespace() && !is_quote(*next))
            {
                text.push(letter);
            }
        }
        out.push(Token::Text(text));
    }
    out
}

/// Whether a switch of a field takes the next part of the code as its value.
fn takes_value(field: &str, switch: char) -> bool {
    match switch {
        '*' | '#' | '@' => true,
        _ => match field {
            "TOC" => "abcdflnopst".contains(switch),
            "SEQ" => "rs".contains(switch),
            "REF" => switch == 'd',
            "HYPERLINK" => "lot".contains(switch),
            "INCLUDEPICTURE" | "INCLUDETEXT" => switch == 'c',
            "INDEX" => "bcdefghklopsz".contains(switch),
            "XE" => "frty".contains(switch),
            "TC" => "fl".contains(switch),
            _ => false,
        },
    }
}

impl Instruction {
    /// Reads a field code. `None` when it has no name.
    #[must_use]
    pub fn parse(code: &str) -> Option<Self> {
        let mut tokens = tokens(code).into_iter().peekable();
        let Token::Text(name) = tokens.next()? else {
            return None;
        };
        let mut out = Self {
            name: name.to_ascii_uppercase(),
            ..Self::default()
        };
        while let Some(token) = tokens.next() {
            match token {
                Token::Text(text) => out.arguments.push(text),
                Token::Switch(name) => {
                    let value = tokens
                        .next_if(|next| {
                            matches!(next, Token::Text(_)) && takes_value(&out.name, name)
                        })
                        .and_then(|token| match token {
                            Token::Text(text) => Some(text),
                            Token::Switch(_) => None,
                        });
                    out.switches.push(Switch { name, value });
                }
            }
        }
        Some(out)
    }

    /// Whether the code has the switch `name`.
    #[must_use]
    pub fn has(&self, name: char) -> bool {
        self.switches.iter().any(|switch| switch.name == name)
    }

    /// The value of the first switch `name`.
    #[must_use]
    pub fn value(&self, name: char) -> Option<&str> {
        self.switches
            .iter()
            .find(|switch| switch.name == name && switch.value.is_some())
            .and_then(|switch| switch.value.as_deref())
    }

    /// The argument at `index`, or an empty text.
    #[must_use]
    pub fn argument(&self, index: usize) -> &str {
        self.arguments.get(index).map_or("", String::as_str)
    }
}

/// The dates that a document keeps, for the fields of the same names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateKind {
    /// The time at which the field is updated (`DATE` and `TIME`).
    Now,
    /// The time at which the document was made (`CREATEDATE`).
    Created,
    /// The time at which the document was last saved (`SAVEDATE`).
    Saved,
    /// The time at which the document was last printed (`PRINTDATE`).
    Printed,
}

/// The text that a field refers to: a bookmark, or a paragraph of a style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bookmark<'a> {
    /// The text between the start and the end of the bookmark.
    pub text: &'a str,
    /// The number of the page on which the bookmark starts, as this page shows it.
    pub page: &'a str,
    /// The list number of the bookmarked paragraph in full, such as `1.a.`. Empty when the
    /// paragraph is in no list.
    pub number: &'a str,
    /// Whether the bookmark comes before the field in the text.
    pub above: bool,
    /// Whether the bookmark is on the page of the field.
    pub same_page: bool,
}

/// A paragraph that [`style_ref`] can choose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StyledText<'a> {
    /// The page of the paragraph, counted from the first one.
    pub page: usize,
    /// The text of the paragraph.
    pub text: &'a str,
}

/// What the fields read from the document. Each method can say `None`, and then the field keeps
/// the result that the file holds.
pub trait FieldSource {
    /// The number of the page of the field, and its format in the section.
    fn page(&self) -> Option<(i64, NumberFormat)> {
        None
    }
    /// The number of pages of the document.
    fn page_count(&self) -> Option<i64> {
        None
    }
    /// The number of the section of the field, from 1.
    fn section(&self) -> Option<i64> {
        None
    }
    /// The number of pages of the section of the field.
    fn section_page_count(&self) -> Option<i64> {
        None
    }
    /// The bookmark `name`.
    fn bookmark(&self, name: &str) -> Option<Bookmark<'_>> {
        let _ = name;
        None
    }
    /// The paragraph for a `STYLEREF` to `style`. `last` is the switch `\l`. See [`style_ref`].
    fn styled_paragraph(&self, style: &str, last: bool) -> Option<Bookmark<'_>> {
        let _ = (style, last);
        None
    }
    /// A date of the document.
    fn date(&self, kind: DateKind) -> Option<DateTime> {
        let _ = kind;
        None
    }
}

/// The paragraph that a `STYLEREF` in a header or footer of `page` shows. `paragraphs` are the
/// paragraphs of the style in document order.
///
/// Word takes the first one of the page, or the last one with `last` (`\l`). When the page has
/// none, it takes the nearest one before the page, and then the first one after it.
#[must_use]
pub fn style_ref<'a>(paragraphs: &[StyledText<'a>], page: usize, last: bool) -> Option<&'a str> {
    let mut on_page = paragraphs.iter().filter(|item| item.page == page);
    let chosen = if last {
        on_page.next_back()
    } else {
        on_page.next()
    };
    chosen
        .or_else(|| paragraphs.iter().rfind(|item| item.page < page))
        .or_else(|| paragraphs.iter().find(|item| item.page > page))
        .map(|item| item.text)
}

/// The counters of the `SEQ` fields of a document, such as `Figure`. Fields must come in
/// document order.
#[derive(Clone, Debug, Default)]
pub struct Sequences {
    counters: Vec<Counter>,
}

#[derive(Clone, Debug)]
struct Counter {
    name: String,
    number: i64,
    /// The highest heading (the smallest level) since the last number.
    heading: Option<usize>,
}

impl Sequences {
    /// Tells the counters that a heading of `level` (1 to 9) comes next in the text. The switch
    /// `\s` starts a sequence again after a heading.
    pub fn pass_heading(&mut self, level: usize) {
        for counter in &mut self.counters {
            counter.heading = Some(counter.heading.map_or(level, |old| old.min(level)));
        }
    }

    /// The number of a `SEQ` field. `None` when the field names no sequence.
    pub fn next_number(&mut self, field: &Instruction) -> Option<i64> {
        let name = field.arguments.first()?.to_lowercase();
        let index = match self
            .counters
            .iter()
            .position(|counter| counter.name == name)
        {
            Some(index) => index,
            None => {
                self.counters.push(Counter {
                    name,
                    number: 0,
                    heading: None,
                });
                self.counters.len() - 1
            }
        };
        let counter = self.counters.get_mut(index)?;
        if field.has('c') {
            return Some(counter.number);
        }
        let level = field.value('s').and_then(|level| level.trim().parse().ok());
        let restarts = level
            .is_some_and(|level: usize| counter.heading.is_some_and(|heading| heading <= level));
        counter.number = match field
            .value('r')
            .and_then(|number| number.trim().parse().ok())
        {
            Some(number) => number,
            None if restarts => 1,
            None => counter.number.saturating_add(1),
        };
        counter.heading = None;
        Some(counter.number)
    }
}

/// The text that Word shows for a field when it updates it. `None` when `source` does not know
/// the answer, or when this crate has no rule for the field; the saved result stays then.
pub fn evaluate(
    field: &Instruction,
    source: &impl FieldSource,
    sequences: &mut Sequences,
) -> Option<String> {
    let number = |number: i64, format: NumberFormat| formatted_number(field, number, format);
    let decimal = NumberFormat::Decimal;
    match field.name.as_str() {
        "PAGE" => source.page().map(|(page, format)| number(page, format)),
        "NUMPAGES" => source.page_count().map(|pages| number(pages, decimal)),
        "SECTION" => source.section().map(|section| number(section, decimal)),
        "SECTIONPAGES" => source
            .section_page_count()
            .map(|pages| number(pages, decimal)),
        "SEQ" => {
            let count = sequences.next_number(field)?;
            let hidden = field.has('h') && !field.has('*');
            Some(if hidden {
                String::new()
            } else {
                number(count, decimal)
            })
        }
        "DATE" => date(field, source, DateKind::Now, "M/d/yyyy"),
        "TIME" => date(field, source, DateKind::Now, "h:mm am/pm"),
        "CREATEDATE" => date(field, source, DateKind::Created, "M/d/yyyy h:mm:ss am/pm"),
        "SAVEDATE" => date(field, source, DateKind::Saved, "M/d/yyyy h:mm:ss am/pm"),
        "PRINTDATE" => date(field, source, DateKind::Printed, "M/d/yyyy h:mm:ss am/pm"),
        "STYLEREF" => source
            .styled_paragraph(field.argument(0), field.has('l'))
            .map(|mark| reference(field, &mark)),
        "PAGEREF" => source.bookmark(field.argument(0)).map(|mark| {
            if field.has('p') {
                position(&mark, true)
            } else {
                formatted_text(field, mark.page)
            }
        }),
        "REF" => source
            .bookmark(field.argument(0))
            .map(|mark| reference(field, &mark)),
        "IF" => condition(field).map(|holds| {
            let text = field.argument(if holds { 3 } else { 4 });
            formatted_text(field, text)
        }),
        "QUOTE" => Some(formatted_text(field, &field.arguments.concat())),
        _ => None,
    }
}

fn date(
    field: &Instruction,
    source: &impl FieldSource,
    kind: DateKind,
    default: &str,
) -> Option<String> {
    let date = source.date(kind)?;
    let text = picture::format_date(&date, field.value('@').unwrap_or(default));
    Some(formatted_text(field, &text))
}

/// The result of `REF` and `STYLEREF`: the text, or the paragraph number with `\n`, `\r` or `\w`,
/// and the word `above` or `below` with `\p`.
fn reference(field: &Instruction, mark: &Bookmark<'_>) -> String {
    let numbered = ['n', 'r', 'w'].into_iter().any(|name| field.has(name));
    let mut text = if numbered {
        let number = mark.number.trim_end_matches('.');
        if number.is_empty() { "0" } else { number }.to_owned()
    } else if field.has('p') {
        return position(mark, false);
    } else {
        formatted_text(field, mark.text)
    };
    if numbered && field.has('p') {
        text.push(' ');
        text.push_str(&position(mark, false));
    }
    text
}

fn position(mark: &Bookmark<'_>, with_page: bool) -> String {
    match (with_page && !mark.same_page, mark.above) {
        (true, _) => format!("on page {}", mark.page),
        (false, true) => "above".to_owned(),
        (false, false) => "below".to_owned(),
    }
}

/// The result of the comparison of an `IF` field, or `None` when the code has no known
/// operator. Two numbers compare as numbers, and all other values as text. The second value of
/// `=` and `<>` can hold `?` for one letter and `*` for any letters.
fn condition(field: &Instruction) -> Option<bool> {
    let (left, operator, right) = (field.argument(0), field.argument(1), field.argument(2));
    let numbers = left
        .trim()
        .parse::<f64>()
        .ok()
        .zip(right.trim().parse::<f64>().ok());
    let order = match numbers {
        Some((left, right)) => left.partial_cmp(&right)?,
        None => left.cmp(right),
    };
    let equal = || {
        if numbers.is_some() {
            order.is_eq()
        } else {
            matches_pattern(left, right)
        }
    };
    Some(match operator {
        "=" => equal(),
        "<>" => !equal(),
        "<" => order.is_lt(),
        "<=" => order.is_le(),
        ">" => order.is_gt(),
        ">=" => order.is_ge(),
        _ => return None,
    })
}

/// Whether `text` fits `pattern`, in which `?` is one letter and `*` any number of letters.
fn matches_pattern(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let mut fits = vec![false; text.len() + 1];
    if let Some(first) = fits.first_mut() {
        *first = true;
    }
    for mark in pattern.chars() {
        let mut next = vec![false; text.len() + 1];
        for index in 0..=text.len() {
            let here = fits.get(index).copied().unwrap_or(false);
            let before = index.checked_sub(1);
            let last = before.and_then(|index| fits.get(index).zip(text.get(index)));
            let fit = if mark == '*' {
                here || before.is_some_and(|index| next.get(index).copied().unwrap_or(false))
            } else {
                last.is_some_and(|(fits, letter)| *fits && (mark == '?' || mark == *letter))
            };
            if let Some(slot) = next.get_mut(index) {
                *slot = fit;
            }
        }
        fits = next;
    }
    fits.last().copied().unwrap_or(false)
}

/// The number format of a general switch such as `\* roman`. The letters of the switch choose
/// between upper and lower case.
fn number_switch(name: &str) -> Option<NumberFormat> {
    let upper = name.chars().next().is_some_and(char::is_uppercase);
    Some(match (name.to_ascii_lowercase().as_str(), upper) {
        ("arabic", _) => NumberFormat::Decimal,
        ("arabicdash", _) => NumberFormat::NumberInDash,
        ("alphabetic", true) => NumberFormat::UpperLetter,
        ("alphabetic", false) => NumberFormat::LowerLetter,
        ("roman", true) => NumberFormat::UpperRoman,
        ("roman", false) => NumberFormat::LowerRoman,
        ("ordinal", _) => NumberFormat::Ordinal,
        ("cardtext", _) => NumberFormat::CardinalText,
        ("ordtext", _) => NumberFormat::OrdinalText,
        ("hex", _) => NumberFormat::Hex,
        _ => return None,
    })
}

fn format_switches(field: &Instruction) -> impl Iterator<Item = &str> {
    let named = |switch: &&Switch| switch.name == '*';
    field
        .switches
        .iter()
        .filter(named)
        .filter_map(|switch| switch.value.as_deref())
}

fn formatted_number(field: &Instruction, number: i64, default: NumberFormat) -> String {
    if let Some(shape) = field.value('#') {
        return picture::format_integer(number, shape);
    }
    let own = format_switches(field).find_map(number_switch);
    let mut text = own.unwrap_or(default).format(number);
    if matches!(
        own,
        Some(NumberFormat::CardinalText | NumberFormat::OrdinalText)
    ) {
        text = text.to_lowercase();
    }
    formatted_text(field, &text)
}

/// Applies the switches for letters: `\* Upper`, `\* Lower`, `\* FirstCap` and `\* Caps`.
fn formatted_text(field: &Instruction, text: &str) -> String {
    let mut out = text.to_owned();
    for name in format_switches(field) {
        out = match name.to_ascii_lowercase().as_str() {
            "upper" => out.to_uppercase(),
            "lower" => out.to_lowercase(),
            "firstcap" => capitals(&out, false),
            "caps" => capitals(&out, true),
            _ => out,
        };
    }
    out
}

/// `text` with a capital at its start, or at the start of each word.
fn capitals(text: &str, each_word: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at_start = true;
    for letter in text.chars() {
        if at_start && letter.is_alphabetic() {
            out.extend(letter.to_uppercase());
            at_start = false;
        } else {
            out.push(letter);
            at_start =
                (at_start && !letter.is_alphanumeric()) || (each_word && letter.is_whitespace());
        }
    }
    out
}
