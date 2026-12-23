//! The headings and the clauses of a document.

use weavon_ast::{Block, Inline, Pandoc};
use weavon_scene::tokens::{TokenKind, inline_tokens};

use crate::address::{Address, Step};
use crate::compare::text_of;

const MAX_TITLE_WORDS: usize = 12;

const KEYWORDS: [&str; 10] = [
    "article",
    "section",
    "clause",
    "schedule",
    "exhibit",
    "annex",
    "appendix",
    "part",
    "chapter",
    "paragraph",
];

/// A heading or a numbered clause, with the text under it up to the next
/// clause of any level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Clause {
    pub(crate) level: i64,
    pub(crate) number: Option<String>,
    pub(crate) title: String,
    pub(crate) address: Address,
    pub(crate) text: String,
}

impl Clause {
    pub(crate) fn label(&self) -> String {
        match (&self.number, self.title.as_str()) {
            (Some(number), "") => number.clone(),
            (Some(number), title) => format!("{number} {title}"),
            (None, title) => title.to_owned(),
        }
    }
}

struct Lead {
    number: Option<String>,
    title: String,
    text: String,
}

/// The clauses of `doc` in order. Text before the first clause is a clause
/// with the title `Preamble` and the level 0.
pub(crate) fn outline(doc: &Pandoc) -> Vec<Clause> {
    let mut out: Vec<Clause> = Vec::new();
    let mut heading_level = 0;
    for (index, block) in doc.blocks.iter().enumerate() {
        let address = Address::new(vec![Step::Block(index as u32)]);
        let mut open = |level: i64, lead: Lead, address: Address| {
            out.push(Clause {
                level,
                number: lead.number,
                title: lead.title,
                address,
                text: lead.text,
            });
        };
        match block {
            Block::Header(b) => {
                heading_level = b.0;
                let (number, title) = split_heading(&plain(&b.2));
                let text = String::new();
                open(
                    b.0,
                    Lead {
                        number,
                        title,
                        text,
                    },
                    address,
                );
                continue;
            }
            Block::Para(inlines) | Block::Plain(inlines) => {
                if let Some(lead) = lead_in(inlines) {
                    let parts = lead.number.as_deref().map_or(1, |n| n.split('.').count());
                    open(heading_level + parts as i64, lead, address);
                    continue;
                }
            }
            Block::OrderedList(b) if b.1.iter().all(|item| item_lead(item).is_some()) => {
                for (item, blocks) in b.1.iter().enumerate() {
                    let Some(mut lead) = item_lead(blocks) else {
                        continue;
                    };
                    if lead.number.is_none() {
                        lead.number = Some(b.0.start.saturating_add(item as i64).to_string());
                    }
                    append(&mut lead.text, &text_of(blocks.get(1..).unwrap_or(&[])));
                    let address = address.clone().then(Step::Item(item as u32));
                    open(heading_level + 1, lead, address);
                }
                continue;
            }
            _ => {}
        }
        let text = text_of(std::slice::from_ref(block));
        match out.last_mut() {
            Some(clause) => append(&mut clause.text, &text),
            None if text.is_empty() => {}
            None => out.push(Clause {
                level: 0,
                number: None,
                title: "Preamble".to_owned(),
                address,
                text,
            }),
        }
    }
    out
}

fn append(text: &mut String, more: &str) {
    if !text.is_empty() && !more.is_empty() {
        text.push('\n');
    }
    text.push_str(more);
}

fn item_lead(item: &[Block]) -> Option<Lead> {
    match item.first() {
        Some(Block::Para(inlines) | Block::Plain(inlines)) => {
            let lead = lead_in(inlines)?;
            (!lead.title.is_empty()).then_some(lead)
        }
        _ => None,
    }
}

/// The number and the title at the start of a paragraph, when the paragraph
/// is a clause: a bold title, a short numbered line, or text after a number
/// with more than one part.
fn lead_in(inlines: &[Inline]) -> Option<Lead> {
    let bold = inlines
        .iter()
        .position(|inline| matches!(inline, Inline::Strong(_)));
    if let Some(at) = bold
        && let (before, [Inline::Strong(title), rest @ ..]) = inlines.split_at(at)
    {
        let before = plain(before);
        let (number, between) = split_number(&before);
        if between.is_empty() && (before.is_empty() || number.is_some()) {
            let title = plain(title);
            let (own, title) = if number.is_none() {
                split_number(&title)
            } else {
                (None, title)
            };
            let number = number.or(own);
            let rest = plain(rest);
            let short = title.split_whitespace().count() <= MAX_TITLE_WORDS;
            if short && !(title.is_empty() && rest.is_empty()) {
                let title = trim_title(&title).to_owned();
                let text = rest.trim_start_matches(['.', ':', ' ']).to_owned();
                return Some(Lead {
                    number,
                    title,
                    text,
                });
            }
        }
    }
    let all = plain(inlines);
    let (number, rest) = split_number(&all);
    let number = number?;
    let short = rest.split_whitespace().count() <= MAX_TITLE_WORDS;
    if short && !all.ends_with(['.', ';', ',', ':']) {
        return Some(Lead {
            number: Some(number),
            title: rest,
            text: String::new(),
        });
    }
    number.contains('.').then_some(Lead {
        number: Some(number),
        title: String::new(),
        text: rest,
    })
}

fn trim_title(title: &str) -> &str {
    title.trim_end_matches(['.', ':', ' '])
}

fn plain(inlines: &[Inline]) -> String {
    let tokens = inline_tokens(inlines);
    let mut out = String::with_capacity(tokens.text().len());
    for token in tokens.tokens() {
        match token.kind {
            TokenKind::Break => out.push(' '),
            _ => out.push_str(tokens.token_text(token)),
        }
    }
    out.trim().to_owned()
}

/// Splits `4.2 Title`, `Article IV - Title`, `§ 7 Title` and `第三条 Title`
/// into the number and the title.
pub(crate) fn split_number(text: &str) -> (Option<String>, String) {
    let text = text.trim();
    match number_end(text) {
        Some((number, rest)) => {
            let title = rest.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '.' | ':' | ')' | '-' | '\u{2013}' | '\u{2014}')
            });
            (Some(number.to_owned()), trim_title(title).to_owned())
        }
        None => (None, trim_title(text).to_owned()),
    }
}

/// Splits a heading, which can have a number with no dot, as in `4 Payment`.
/// A longer number can be a year.
fn split_heading(text: &str) -> (Option<String>, String) {
    let plain = text.split_once(' ').filter(|(number, title)| {
        let is_number = number.len() <= 2 && number.bytes().all(|b| b.is_ascii_digit());
        !number.is_empty() && is_number && title.starts_with(char::is_uppercase)
    });
    match plain {
        Some((number, title)) => (Some(number.to_owned()), trim_title(title).to_owned()),
        None => split_number(text),
    }
}

fn number_end(text: &str) -> Option<(&str, &str)> {
    if let Some(rest) = text.strip_prefix(['\u{7B2C}', '\u{C81C}']) {
        let end = rest
            .find(is_article_mark)
            .filter(|&end| (1..=24).contains(&end))?;
        let (number, rest) = rest.split_at(end);
        let counts = |c: char| c.is_numeric() || "一二三四五六七八九十百千〇零".contains(c);
        let after = rest.chars().next().map_or(0, char::len_utf8);
        return number
            .chars()
            .all(counts)
            .then(|| (number, rest.get(after..).unwrap_or("")));
    }
    let (keyword, rest) = match text.strip_prefix('\u{A7}') {
        Some(rest) => (true, rest.trim_start()),
        None => match text.split_once(char::is_whitespace) {
            Some((word, rest)) if KEYWORDS.contains(&word.to_lowercase().as_str()) => {
                (true, rest.trim_start())
            }
            _ => (false, text),
        },
    };
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .unwrap_or(rest.len());
    let (word, after) = rest.split_at(end);
    let number = word.trim_end_matches('.');
    let digits = number.split('.').all(|part| {
        !part.is_empty() && part.len() <= 4 && part.bytes().all(|b| b.is_ascii_digit())
    });
    let marked = word.ends_with('.') || after.starts_with(')') || number.contains('.');
    let letters = keyword
        && !number.is_empty()
        && (number.len() == 1 || number.bytes().all(|b| b"IVXLCDM".contains(&b)))
        && number.bytes().all(|b| b.is_ascii_uppercase());
    let closed = after.is_empty() || !after.starts_with(['%', ',', '/', '$']);
    ((digits && (keyword || marked) || letters) && closed).then_some((number, after))
}

fn is_article_mark(c: char) -> bool {
    matches!(
        c,
        '条' | '條' | '章' | '節' | '节' | '款' | '조' | '장' | '절'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_split_from_titles() {
        let cases = [
            ("4.2 Payment terms", Some("4.2"), "Payment terms"),
            ("4. Payment terms.", Some("4"), "Payment terms"),
            ("4) Payment", Some("4"), "Payment"),
            ("ARTICLE IV - Payment", Some("IV"), "Payment"),
            ("Section 12: Notices", Some("12"), "Notices"),
            ("Schedule A Fees", Some("A"), "Fees"),
            ("\u{A7} 7 Haftung", Some("7"), "Haftung"),
            ("第三条 保密", Some("三"), "保密"),
            ("제2조 비밀유지", Some("2"), "비밀유지"),
            ("30 days after delivery", None, "30 days after delivery"),
            ("Section headings", None, "Section headings"),
            ("Part of the price", None, "Part of the price"),
            ("1,000 units", None, "1,000 units"),
            ("", None, ""),
        ];
        for (text, number, title) in cases {
            let (found, rest) = split_number(text);
            assert_eq!((found.as_deref(), rest.as_str()), (number, title), "{text}");
        }
        let cases = [
            ("4 Payment", Some("4"), "Payment"),
            ("4.2 Payment", Some("4.2"), "Payment"),
            ("2024 Results", None, "2024 Results"),
            ("30 days of notice", None, "30 days of notice"),
        ];
        for (text, number, title) in cases {
            let (found, rest) = split_heading(text);
            assert_eq!((found.as_deref(), rest.as_str()), (number, title), "{text}");
        }
    }
}
