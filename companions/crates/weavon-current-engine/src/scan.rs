use std::ops::Range;

use crate::label::{ParagraphLabel, PartLabel, SectionNumber};

pub(crate) struct Line {
    pub(crate) span: Range<usize>,
    pub(crate) lead: Lead,
}

pub(crate) enum Lead {
    Part {
        label: PartLabel,
        id: Range<usize>,
        title: String,
    },
    Section {
        number: SectionNumber,
        id: Range<usize>,
        title: String,
        sign: bool,
        heading_only: bool,
        marks: Vec<Mark>,
    },
    Paragraphs(Vec<Mark>),
    Heading,
    Closing,
    Unclear {
        numbered: bool,
    },
    Text {
        heading_like: bool,
        note: bool,
    },
}

#[derive(Clone)]
pub(crate) struct Mark {
    pub(crate) label: ParagraphLabel,
    pub(crate) until: Option<ParagraphLabel>,
    pub(crate) span: Range<usize>,
    pub(crate) inline: bool,
}

pub(crate) struct Segment {
    pub(crate) lines: Range<usize>,
    pub(crate) signed: bool,
}

pub(crate) fn segments(text: &str) -> (Vec<Line>, Vec<Segment>) {
    let mut lines = lines(text);
    let is_attachment = |line: &Line| match &line.lead {
        Lead::Part { label, .. } => label.kind().is_attachment(),
        _ => false,
    };
    let mut starts: Vec<usize> = (0..lines.len())
        .filter(|i| *i == 0 || is_attachment(&lines[*i]))
        .collect();
    starts.push(lines.len());
    let segments: Vec<Segment> = starts
        .windows(2)
        .map(|pair| {
            let lines = &mut lines[pair[0]..pair[1]];
            Segment {
                lines: pair[0]..pair[1],
                signed: settle(text, lines),
            }
        })
        .collect();
    (lines, segments)
}

fn settle(text: &str, lines: &mut [Line]) -> bool {
    let signed = lines
        .iter()
        .any(|line| matches!(line.lead, Lead::Section { sign: true, .. }));
    if signed {
        settle_signed(lines);
    }
    let Some((first, rest)) = lines.split_first_mut() else {
        return signed;
    };
    let Lead::Part { label, title, .. } = &mut first.lead else {
        return signed;
    };
    if !label.kind().is_attachment() {
        return signed;
    }
    let numbered = rest.iter().any(|line| match &line.lead {
        Lead::Section { .. } => true,
        Lead::Part { label, .. } => !label.kind().is_attachment(),
        _ => false,
    });
    for (i, line) in rest.iter_mut().enumerate() {
        if !matches!(
            line.lead,
            Lead::Text {
                heading_like: true,
                ..
            }
        ) {
            continue;
        }
        if i == 0 && title.is_empty() {
            title.push_str(&text[line.span.clone()]);
        } else if !numbered {
            line.lead = Lead::Heading;
        }
    }
    signed
}

/// In a text where each section has a `\u{a7}`, a bare number is not a section,
/// and a subpart or an article stands directly before a section.
fn settle_signed(lines: &mut [Line]) {
    let mut before_heading = true;
    for line in lines.iter_mut().rev() {
        match &line.lead {
            Lead::Section { sign: false, .. } | Lead::Unclear { numbered: true } => {
                line.lead = Lead::Text {
                    heading_like: false,
                    note: false,
                };
                before_heading = false;
            }
            Lead::Part { label, .. } if !label.kind().is_attachment() => {
                if !before_heading {
                    line.lead = Lead::Unclear { numbered: false };
                }
            }
            Lead::Section { .. } | Lead::Part { .. } => before_heading = true,
            Lead::Text {
                heading_like: true, ..
            } => {}
            _ => before_heading = false,
        }
    }
}

fn lines(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut offset = 0;
    for raw in text.split('\n') {
        let start = offset + (raw.len() - raw.trim_start().len());
        let line = raw.trim();
        if !line.is_empty() {
            lines.push(Line {
                span: start..start + line.len(),
                lead: read_lead(line, start),
            });
        }
        offset += raw.len() + 1;
    }
    lines
}

fn read_lead(line: &str, start: usize) -> Lead {
    if line.starts_with('(') {
        let marks = marks(line, start);
        if marks.first().is_some_and(|mark| !mark.inline) {
            return Lead::Paragraphs(marks);
        }
        if leading_label(line).is_some() {
            return Lead::Unclear { numbered: false };
        }
    }
    let is_table_row = line.contains('|') || is_contents_line(line);
    let heading = || part_lead(line, start).or_else(|| section_lead(line, start));
    (!is_table_row)
        .then(heading)
        .flatten()
        .or_else(|| is_closing(line).then_some(Lead::Closing))
        .unwrap_or_else(|| Lead::Text {
            heading_like: is_heading_like(line),
            note: is_note(line),
        })
}

fn marks(text: &str, start: usize) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find('(') {
        let at = from + found;
        from = at + 1;
        let before = text[..at].trim_end();
        let follows_mark = marks.last().map_or(before.is_empty(), |mark| {
            mark.span.end == start + before.len()
        });
        let after_heading = before.ends_with(['.', ':', '\u{2014}', '-']);
        if !follows_mark && !after_heading {
            continue;
        }
        let Some((label, until, len)) = mark_at(&text[at..]) else {
            continue;
        };
        let inline = !follows_mark || marks.last().is_some_and(|mark| mark.inline);
        if inline && label.readings().all(|(_, position)| position != 1) {
            continue;
        }
        marks.push(Mark {
            label,
            until,
            span: start + at..start + at + len,
            inline,
        });
        from = at + len;
    }
    marks
}

pub(crate) fn leading_label(text: &str) -> Option<(ParagraphLabel, &str)> {
    let inside = text.strip_prefix('(')?;
    let len = inside.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let after = inside[len..].strip_prefix(')')?;
    Some((ParagraphLabel::new(&inside[..len]).ok()?, after))
}

pub(crate) fn leading_labels(text: &str) -> Vec<(usize, ParagraphLabel)> {
    let mut labels = Vec::new();
    let mut rest = text;
    while let Some((label, after)) = leading_label(rest) {
        labels.push((text.len() - rest.len(), label));
        rest = after.trim_start_matches(' ');
    }
    labels
}

fn mark_at(text: &str) -> Option<(ParagraphLabel, Option<ParagraphLabel>, usize)> {
    let (label, after) = leading_label(text)?;
    if let Some((until, rest)) = reserved_range_end(after) {
        return Some((label, Some(until), text.len() - rest.len()));
    }
    if after.starts_with(|c: char| c.is_lowercase() || matches!(c, ',' | ';' | '.')) {
        return None;
    }
    Some((label, None, text.len() - after.len()))
}

fn reserved_range_end(after: &str) -> Option<(ParagraphLabel, &str)> {
    let joined = after.trim_start();
    let (until, rest) = ["-", "\u{2013}", "\u{2014}", "through ", "and "]
        .into_iter()
        .find_map(|joint| joined.strip_prefix(joint))
        .and_then(|next| leading_label(next.trim_start()))?;
    let reserved = rest.trim_start().get(.."[reserved]".len())?;
    reserved
        .eq_ignore_ascii_case("[reserved]")
        .then_some((until, rest))
}

fn part_lead(line: &str, start: usize) -> Option<Lead> {
    let (label, id_end) = PartLabel::at_start(line)?;
    let rest = line[id_end..].trim();
    let part = |title: &str| Lead::Part {
        id: start..start + id_end,
        title: title.trim().to_owned(),
        label,
    };
    let unclear = Lead::Unclear { numbered: false };
    let is_sentence = rest.ends_with(['.', ';', ',']);
    let title = rest.trim_start_matches(|c: char| {
        matches!(c, '-' | '\u{2013}' | '\u{2014}' | ':' | '.') || c.is_whitespace()
    });
    let capital_word = line.bytes().take_while(u8::is_ascii_uppercase).count() > 1;
    let lead = if rest.is_empty() {
        part("")
    } else if rest.starts_with(['-', '\u{2013}', '\u{2014}']) {
        part(title)
    } else if rest.starts_with([':', '.']) || capital_word {
        if is_sentence && title.split_whitespace().count() > 12 {
            unclear
        } else {
            part(title)
        }
    } else if rest.starts_with(char::is_lowercase) || rest.starts_with(['(', ',', ';']) {
        if is_sentence || !(rest.starts_with("to ") || rest.starts_with('(')) {
            return None;
        }
        part(title)
    } else if is_sentence || title.split_whitespace().count() > 12 {
        unclear
    } else {
        part(title)
    };
    Some(lead)
}

fn section_lead(line: &str, start: usize) -> Option<Lead> {
    if line.starts_with("\u{a7}\u{a7}") {
        return Some(Lead::Unclear { numbered: false });
    }
    let (sign, after_word) = if let Some(rest) = line.strip_prefix('\u{a7}') {
        (true, rest.trim_start())
    } else {
        let word = ["section ", "sec. "].into_iter().find(|word| {
            line.get(..word.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(word))
        });
        (false, line[word.map_or(0, str::len)..].trim_start())
    };
    let bare = after_word.len() == line.len();
    let (number, after) = SectionNumber::at_start(after_word)?;
    let id_start = line.len() - after_word.len();
    let id = start + id_start..start + id_start + number.as_str().len();
    let dotted = after.starts_with(['.', ':']);
    let after = after.strip_prefix(['.', ':']).unwrap_or(after);
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = after.trim();
    let opens = rest.is_empty()
        || rest.starts_with(|c: char| {
            c.is_uppercase()
                || matches!(c, '"' | '\u{201c}' | '[' | '\u{2014}' | '-')
                || (sign && c.is_ascii_digit())
        })
        || mark_at(rest)
            .is_some_and(|(.., len)| !rest[len..].trim_start().starts_with(char::is_lowercase));
    if !opens {
        let counts = rest.starts_with(char::is_lowercase) && (dotted || number.groups() > 1);
        return (bare && counts).then_some(Lead::Unclear { numbered: true });
    }
    if bare && number.groups() == 1 && !dotted && !number.has_letter() {
        let short = number.as_str().len() <= 3 && !rest.is_empty();
        return (short && is_heading_like(rest)).then_some(Lead::Unclear { numbered: true });
    }
    Some(Lead::Section {
        id,
        sign,
        title: section_title(rest).to_owned(),
        heading_only: is_heading_like(rest.trim_end_matches('.'))
            || (sign && is_one_sentence(rest)),
        marks: marks(rest, start + line.len() - rest.len()),
        number,
    })
}

pub(crate) fn perhaps_section(line: &Line, text: &str) -> Option<SectionNumber> {
    if !matches!(line.lead, Lead::Text { .. } | Lead::Unclear { .. }) {
        return None;
    }
    let line = &text[line.span.clone()];
    let (number, after) = SectionNumber::at_start(line)?;
    let is_row = line.contains('|') || is_contents_line(line);
    (!is_row && after.starts_with(['.', ':', ' ', '\t'])).then_some(number)
}

/// Tells if the line is a line of a table of contents, which ends in a tab or
/// a row of points and the number of a page.
fn is_contents_line(line: &str) -> bool {
    let entry = line.trim_end_matches(|c: char| c.is_ascii_digit());
    let leader = entry.trim_end_matches([' ', '.', '\t']);
    let gap = &entry[leader.len()..];
    entry.len() < line.len()
        && !leader.is_empty()
        && (gap.contains('\t') || gap.matches('.').count() > 3)
}

fn section_title(rest: &str) -> &str {
    let end = rest
        .char_indices()
        .find(|(i, c)| {
            matches!(c, ':' | '\u{2014}')
                || (*c == '.' && rest[i + 1..].chars().next().is_none_or(char::is_whitespace))
        })
        .map_or(rest.len(), |(i, _)| i);
    rest[..end].trim()
}

fn is_closing(line: &str) -> bool {
    const FORMULAS: [&str; 6] = [
        "in witness whereof",
        "in witness thereof",
        "[signature page",
        "[signatures",
        "[remainder of",
        "[the remainder of",
    ];
    let lower = line.to_lowercase();
    FORMULAS.iter().any(|formula| lower.starts_with(formula))
}

fn is_note(line: &str) -> bool {
    const STARTS: [&str; 9] = [
        "(authority",
        "(approved by the office",
        "(information collection",
        "(sec. ",
        "(secs. ",
        "note",
        "cross reference",
        "editorial note",
        "effective date note",
    ];
    let lower = line.to_lowercase();
    STARTS.iter().any(|start| lower.starts_with(start))
}

/// Tells if a line after a `\u{a7}` is only a heading. A point after one capital
/// letter is an abbreviation, as in `U.S. carriers`.
fn is_one_sentence(line: &str) -> bool {
    !line.contains("(a)")
        && line.match_indices(['.', '?', '!']).all(|(at, _)| {
            let before = line[..at].chars().rev().take_while(|c| c.is_alphanumeric());
            let after = line[at + 1..].trim_start();
            after.len() == line.len() - at - 1 || after.is_empty() || before.count() == 1
        })
}

fn is_heading_like(line: &str) -> bool {
    const SMALL: [&str; 14] = [
        "a", "an", "and", "as", "at", "by", "for", "from", "in", "of", "on", "or", "the", "to",
    ];
    let words: Vec<&str> = line.split_whitespace().collect();
    let capitalised = words.iter().all(|word| {
        SMALL.contains(word)
            || word
                .chars()
                .find(|c| c.is_alphabetic())
                .is_none_or(char::is_uppercase)
    });
    words.len() <= 12
        && line.chars().any(char::is_alphabetic)
        && line.starts_with(|c: char| c.is_uppercase() || c == '"' || c == '\u{201c}')
        && !line.ends_with(['.', ';', ':', ',', '?', '!'])
        && capitalised
}
