use std::ops::Range;

use weavon_ast::slicing::SliceExt as _;

use super::{EntityKind, Found, Scan, digits_end, is_space, spaces_end};
use crate::error::Result;

const SIGNS: &str =
    "US$ usd HK$ hkd C$ cad A$ aud S$ sgd $ usd \u{20AC} eur \u{A3} gbp \u{A5} jpy \u{20B9} inr";
const CODES: &str = "aud brl cad chf cny dkk eur gbp hkd inr jpy krw mxn nok nzd sek sgd usd zar";
const SCALES: &str = "thousand million billion trillion";

pub(crate) fn scales() -> impl Iterator<Item = (&'static str, u32)> {
    SCALES
        .split(' ')
        .enumerate()
        .map(|(i, word)| (word, (i as u32 + 1) * 3))
}

pub(crate) fn signs() -> impl Iterator<Item = (&'static str, &'static str)> {
    let mut parts = SIGNS.split(' ');
    std::iter::from_fn(move || Some((parts.next()?, parts.next()?)))
}

pub(crate) fn is_code(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_uppercase())
        && CODES.split(' ').any(|code| code.eq_ignore_ascii_case(text))
}

struct Number {
    negative: bool,
    whole: String,
    fraction: String,
    span: Range<usize>,
}

/// The spans of the amounts found so far, which never overlap, in two lists
/// sorted by start. `run` holds the spans of the current pass over the text,
/// so a new span can overlap only the last one. `settled` holds the spans of
/// the earlier passes. A span that starts before the last span of `run`
/// begins a new pass.
#[derive(Default)]
struct Taken {
    settled: Vec<Range<usize>>,
    run: Vec<Range<usize>>,
}

impl Taken {
    fn take_if_free(&mut self, span: &Range<usize>) -> bool {
        if self.run.last().is_some_and(|last| span.start < last.start) {
            self.settle();
        }
        let after = self
            .settled
            .partition_point(|taken| taken.end <= span.start);
        let in_settled = self
            .settled
            .get(after)
            .is_some_and(|taken| taken.start < span.end);
        if in_settled || self.run.last().is_some_and(|last| span.start < last.end) {
            return false;
        }
        self.run.push(span.clone());
        true
    }

    fn settle(&mut self) {
        let (mut earlier, mut later) = (self.settled.len(), self.run.len());
        self.settled.resize(earlier + later, 0..0);
        while let Some(last) = later.checked_sub(1) {
            let span = match earlier.checked_sub(1) {
                Some(before) if self.settled[before].start > self.run[last].start => {
                    earlier = before;
                    self.settled[before].clone()
                }
                _ => {
                    later = last;
                    self.run[last].clone()
                }
            };
            self.settled[earlier + later] = span;
        }
        self.run.clear();
    }
}

pub(super) fn amounts(scan: &Scan<'_>, found: &mut Found<'_>) -> Result<()> {
    if !scan.has_digit {
        return Ok(());
    }
    let mut taken = Taken::default();
    let mut push = |span: Range<usize>, code: &str, number: &Number, scale: u32| {
        if !taken.take_if_free(&span) {
            return Ok(());
        }
        found.push(scan.entity(
            EntityKind::Amount,
            weavon_data::concat3(code, " ", &value(number, scale as usize)),
            span,
        ))
    };
    let ends_a_sign = |c| matches!(c, '$' | '\u{20AC}' | '\u{A3}' | '\u{A5}' | '\u{20B9}');
    let has_sign = scan.text.contains(ends_a_sign);
    for (sign, code) in signs().take_while(|_| has_sign) {
        for (start, _) in scan.text.match_indices(sign) {
            if !scan.boundary_before(start) {
                continue;
            }
            let at = start + sign.len();
            let at = if scan.text.at(at..).starts_with(' ') {
                at + 1
            } else {
                at
            };
            let Some(mut number) = number_at(scan, at) else {
                continue;
            };
            let start = match minus_before(scan, start) {
                Some(_) if number.negative => continue,
                Some(minus) => {
                    number.negative = true;
                    minus
                }
                None => start,
            };
            let (scale, end) = scale_after(scan, number.span.end);
            push(start..end, code, &number, scale)?;
        }
    }
    for code in CODES.split(' ') {
        for start in scan.words(code) {
            let end = start + code.len();
            let written = scan.text.at(start..end);
            if written.bytes().any(|byte| byte.is_ascii_lowercase()) {
                continue;
            }
            let at = spaces_end(scan.text, end);
            if at > end
                && let Some(number) = number_at(scan, at)
            {
                let (scale, end) = scale_after(scan, number.span.end);
                push(start..end, code, &number, scale)?;
            } else if let Some((number, scale)) = number_before(scan, start) {
                push(number.span.start..end, code, &number, scale)?;
            }
        }
    }
    Ok(())
}

fn minus_before(scan: &Scan<'_>, at: usize) -> Option<usize> {
    let minus = at.checked_sub(1)?;
    (scan.text.at(..at).ends_with('-') && scan.boundary_before(minus)).then_some(minus)
}

fn number_at(scan: &Scan<'_>, at: usize) -> Option<Number> {
    let text = scan.text;
    let negative = text.at(at..).starts_with('-');
    let digits = at + usize::from(negative);
    let first = digits_end(text, digits);
    let mut whole = text.at(digits..first).to_owned();
    let mut end = first;
    while first > digits && text.at(end..).starts_with(',') && first - digits <= 3 {
        let group = digits_end(text, end + 1);
        if group - end - 1 != 3 {
            break;
        }
        whole.push_str(text.at(end + 1..group));
        end = group;
    }
    let mut fraction = String::new();
    if text.at(end..).starts_with('.') {
        let fraction_end = digits_end(text, end + 1);
        if fraction_end > end + 1 {
            fraction.push_str(text.at(end + 1..fraction_end));
            end = fraction_end;
        }
    }
    if end == digits {
        return None;
    }
    let more_groups = text.at(end..).starts_with(',') && digits_end(text, end + 1) > end + 1;
    if more_groups || !scan.boundary_after(end) {
        return None;
    }
    Some(Number {
        negative,
        whole,
        fraction,
        span: at..end,
    })
}

fn scale_after(scan: &Scan<'_>, end: usize) -> (u32, usize) {
    let at = spaces_end(scan.text, end);
    if at == end {
        return (0, end);
    }
    scales()
        .find(|&(word, _)| {
            scan.lower.at(at..).starts_with(word) && scan.boundary_after(at + word.len())
        })
        .map_or((0, end), |(word, power)| (power, at + word.len()))
}

fn number_before(scan: &Scan<'_>, code: usize) -> Option<(Number, u32)> {
    let head = scan.text.at(..code).trim_end_matches(is_space);
    if head.len() == code {
        return None;
    }
    let (head, scale) = scales()
        .find_map(|(word, power)| {
            let rest = scan.lower.at(..head.len()).strip_suffix(word)?;
            (rest.len() < head.len() && rest.ends_with(' ')).then(|| (rest.trim_end(), power))
        })
        .unwrap_or((head, 0));
    let numeric = head.len()
        - head
            .bytes()
            .rev()
            .take_while(|b| b.is_ascii_digit() || matches!(b, b',' | b'.'))
            .count();
    let mut start = numeric
        + head
            .at(numeric..)
            .bytes()
            .take_while(|b| !b.is_ascii_digit())
            .count();
    if head.at(numeric..start).ends_with('.') {
        start -= 1;
    }
    let start = minus_before(scan, start).unwrap_or(start);
    if !scan.boundary_before(start) {
        return None;
    }
    let number = number_at(scan, start).filter(|number| number.span.end == head.len())?;
    Some((number, scale))
}

fn value(number: &Number, scale: usize) -> String {
    let mut whole = number.whole.clone();
    let mut fraction = number.fraction.clone();
    let moved = scale.min(fraction.len());
    whole.push_str(fraction.at(..moved));
    fraction.drain(..moved);
    whole.extend(std::iter::repeat_n('0', scale - moved));
    let whole = whole.trim_start_matches('0');
    let fraction = fraction.trim_end_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let sign = if number.negative && (whole != "0" || !fraction.is_empty()) {
        "-"
    } else {
        ""
    };
    if fraction.is_empty() {
        weavon_data::concat2(sign, whole)
    } else {
        weavon_data::concat4(sign, whole, ".", fraction)
    }
}
