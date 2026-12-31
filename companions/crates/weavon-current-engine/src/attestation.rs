//! RFC 1 checks both the literal words in the schema and the tokens of a field name.

use std::ops::Range;

use crate::resolution::{Refusal, RefusalReason};
use crate::{Document, Step};

pub(crate) fn forbidden() -> Refusal {
    Refusal::new(
        RefusalReason::SignatureOrAttestationForbidden,
        "A person must complete the signature or attestation.",
    )
}

const SIGNATURE_LINE: [&str; 16] = [
    "sign",
    "signed",
    "signatory",
    "signature",
    "signatures",
    "signaturer",
    "esignature",
    "signaturedate",
    "datesigned",
    "initials",
    "attest",
    "notary",
    "witness",
    "sworn",
    "affiant",
    "subscribed",
];

/// Tells if one of `ranges`, which are in order, is in a signature.
pub(crate) fn protected_targets(document: &Document, ranges: &[Range<usize>]) -> bool {
    let is_closing = |range| {
        let holder = document.innermost(range).address();
        holder.steps().contains(&Step::Closing)
    };
    ranges.iter().any(is_closing) || touched_lines(document.text(), ranges).any(is_signature_line)
}

/// Returns each line that one of `ranges` touches. The ranges are in order,
/// and a line comes one time only, because a file can be one long line.
pub(crate) fn touched_lines<'a>(
    text: &'a str,
    ranges: impl IntoIterator<Item = &'a Range<usize>>,
) -> impl Iterator<Item = &'a str> {
    let mut next = 0;
    ranges.into_iter().flat_map(move |range| {
        let start = text
            .get(next..range.start)
            .map(|gap| gap.rfind('\n').map_or(next, |at| next + at + 1));
        let start = start.unwrap_or(next);
        let lines = if start <= range.end {
            let end = text[range.end..]
                .find('\n')
                .map_or(text.len(), |at| range.end + at);
            next = end + 1;
            &text[start..end]
        } else {
            ""
        };
        lines.lines()
    })
}

fn is_signature_line(line: &str) -> bool {
    has_signature_mark(line)
        || line.split_once(':').is_some_and(|(label, _)| {
            let words = tokens(label);
            words.len() <= 4 && words.iter().any(|w| SIGNATURE_LINE.contains(&w.as_str()))
        })
}

/// A drafter prints `/s/` in front of the name of a person who signed. In an
/// office symbol such as `L/S/EX` it has no such meaning.
pub(crate) fn has_signature_mark(text: &str) -> bool {
    text.match_indices('/').any(|(at, _)| {
        let Some(rest) = text[at..]
            .strip_prefix("/s/")
            .or_else(|| text[at..].strip_prefix("/S/"))
        else {
            return false;
        };
        !text[..at].ends_with(char::is_alphanumeric) || !rest.starts_with(char::is_alphanumeric)
    })
}

pub(crate) fn protected(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("/s/") {
        return true;
    }
    let literal: Vec<_> = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|s| !s.is_empty())
        .collect();
    if literal.iter().any(|word| {
        matches!(
            *word,
            "datesigned"
                | "signaturedate"
                | "initials"
                | "certification"
                | "certifier"
                | "certify"
                | "consent"
                | "signature"
        )
    }) || literal
        .iter()
        .enumerate()
        .any(|(i, _)| prompt(&literal[i..], false))
    {
        return true;
    }

    let tokens = tokens(text);
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    tokens == ["initial"]
        || tokens.iter().enumerate().any(|(i, token)| {
            matches!(
                *token,
                "sign"
                    | "signed"
                    | "signatory"
                    | "signature"
                    | "signatures"
                    | "signaturer"
                    | "esignature"
                    | "signaturedate"
                    | "datesigned"
                    | "initials"
                    | "authorize"
                    | "authorized"
                    | "authorization"
                    | "certify"
                    | "certifier"
                    | "certification"
                    | "attest"
                    | "attestation"
                    | "attesting"
                    | "perjury"
                    | "penalty"
                    | "consent"
                    | "declare"
                    | "declaration"
                    | "sworn"
                    | "notary"
                    | "witness"
                    | "affiant"
                    | "subscribed"
            ) || prompt(&tokens[i..], true)
        })
}

fn tokens(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut start = 0;
    for (i, &byte) in bytes.iter().enumerate() {
        if !byte.is_ascii_alphanumeric() {
            if start < i {
                tokens.push(text[start..i].to_ascii_lowercase());
            }
            start = i + 1;
        } else if i > start {
            let prev = bytes[i - 1];
            let next_lower = bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase);
            if byte.is_ascii_digit() != prev.is_ascii_digit()
                || (byte.is_ascii_uppercase() && (prev.is_ascii_lowercase() || next_lower))
            {
                tokens.push(text[start..i].to_ascii_lowercase());
                start = i;
            }
        }
    }
    if start < bytes.len() {
        tokens.push(text[start..].to_ascii_lowercase());
    }
    tokens
}

fn prompt(words: &[&str], normalized: bool) -> bool {
    match words {
        ["certified", "by", ..]
        | [
            "initial",
            "here" | "below" | "above" | "each" | "every" | "this" | "all",
            ..,
        ] => true,
        ["certified", "that", ..]
        | ["acknowledge", "and", "agree", ..]
        | ["please", "initial", ..]
        | ["initial", "the" | "on" | "page" | "box", ..] => normalized,
        ["accept" | "agree", tail @ ..] => {
            let tail = tail.strip_prefix(&["to"]).unwrap_or(tail);
            let tail = match tail {
                ["the", rest @ ..] => rest,
                ["these", rest @ ..] if normalized => rest,
                _ => tail,
            };
            matches!(tail, ["terms" | "conditions", ..])
        }
        _ => false,
    }
}
