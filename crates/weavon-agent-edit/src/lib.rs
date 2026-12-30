//! Revision-bound selections for document edits.
//! A resolver supplies the original records in source order. Only the value
//! following each anchor is editable. A leading space continues a value.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

use std::fmt;
use weavon_base::hash::{Digest32, Sha256};

/// A resolved span. Its target stays with the host and is never read from edited text.
#[derive(Debug)]
pub struct Span<T> {
    /// A unique, whitespace-free identifier beginning with a number sign.
    pub anchor: String,
    /// Original source text without escaping.
    pub text: String,
    /// A typed target in the original revision.
    pub target: T,
}

/// A host resolves a selection against the same immutable input on checkout and commit.
pub trait Resolver {
    /// The host's coordinate type.
    type Target;
    /// Resolution or input failure.
    type Error;
    /// Convert an invalid checkout to a host error.
    fn refuse(reason: Refusal) -> Self::Error;
    /// Return all matching spans in source order, or refuse an ambiguous selection.
    fn resolve(&self, selection: &str) -> Result<Vec<Span<Self::Target>>, Self::Error>;
}

/// Why an edit cannot be staged.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The revision, source, selection, or span contents have changed.
    Stale,
    /// No selection, or a missing anchor.
    Missing,
    /// A repeated or out-of-order anchor.
    Ambiguous,
    /// An invalid header, anchor or continuation.
    Malformed,
    /// The selection exceeds the host's byte budget.
    Limit,
}
impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stale => "E_ADDRESS_STALE The source revision or checkout selection changed.",
            Self::Missing => "E_NOT_FOUND The selection or an anchor is missing.",
            Self::Ambiguous => {
                "E_AMBIGUOUS_LOCATOR The checkout has repeated or reordered anchors."
            }
            Self::Malformed => "E_INVALID_LOCATOR Invalid checkout header or anchor.",
            Self::Limit => "E_LIMIT The checkout exceeds its byte limit.",
        })
    }
}
impl std::error::Error for Refusal {}

/// A verified selection. Splices are returned only after every record matches.
#[derive(Debug)]
pub struct Checkout<T> {
    header: String,
    spans: Vec<Span<T>>,
    limit: usize,
}

/// The original and edited values of one changed span.
#[derive(Debug)]
pub struct Splice<T> {
    /// Resolved in the original input.
    pub target: T,
    /// Exact original span.
    pub before: String,
    /// Edited span.
    pub after: String,
}

fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

/// Build a bounded checkout against the digest of the original package.
///
/// # Errors
///
/// Refuses empty or ambiguous selections and oversized views.
pub fn checkout<R: Resolver>(
    source: &str,
    revision: [u8; 32],
    selection: &str,
    resolver: &R,
    limit: usize,
) -> Result<Checkout<R::Target>, R::Error> {
    if selection.contains(['\r', '\n']) {
        return Err(R::refuse(Refusal::Malformed));
    }
    let spans = resolver.resolve(selection)?;
    if spans.is_empty() {
        return Err(R::refuse(Refusal::Missing));
    }
    let mut hash = Sha256::new();
    field(&mut hash, source.as_bytes());
    field(&mut hash, &revision);
    field(&mut hash, selection.as_bytes());
    let mut seen: Vec<&str> = Vec::with_capacity(spans.len());
    let mut length = 0usize;
    let mut sorted = true;
    for span in &spans {
        if !span.anchor.starts_with('#')
            || span.anchor.contains(char::is_whitespace)
            || span.text.contains('\r')
        {
            return Err(R::refuse(Refusal::Malformed));
        }
        let anchor = span.anchor.as_str();
        if let Some(&prev) = seen.last() {
            match prev.cmp(anchor) {
                std::cmp::Ordering::Equal => return Err(R::refuse(Refusal::Ambiguous)),
                std::cmp::Ordering::Greater => sorted = false,
                std::cmp::Ordering::Less => {}
            }
        }
        seen.push(anchor);
        field(&mut hash, span.anchor.as_bytes());
        field(&mut hash, span.text.as_bytes());
        length = length
            .saturating_add(span.anchor.len() + 2)
            .saturating_add(span.text.len())
            .saturating_add(span.text.matches('\n').count());
        if length > limit {
            return Err(R::refuse(Refusal::Limit));
        }
    }
    if !sorted {
        seen.sort_unstable();
        if seen.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(R::refuse(Refusal::Ambiguous));
        }
    }
    let header = format!(
        "weavon.checkout v1 base_sha256={} view_sha256={}\nselection {selection}\n",
        Digest32::from_bytes(revision),
        hash.finalize()
    );
    if header.len().saturating_add(length) > limit {
        return Err(R::refuse(Refusal::Limit));
    }
    Ok(Checkout {
        header,
        spans,
        limit,
    })
}

/// Read the selection to resolve again against the supplied input.
///
/// # Errors
///
/// The header is missing or malformed.
pub fn selection(text: &str) -> Result<&str, Refusal> {
    text.lines()
        .nth(1)
        .and_then(|s| s.strip_prefix("selection "))
        .ok_or(Refusal::Malformed)
}

impl<T> Checkout<T> {
    /// Write exact text after each anchor.
    pub fn render(&self) -> String {
        let mut text = self.header.clone();
        for span in &self.spans {
            text.push_str(&span.anchor);
            for line in span.text.split('\n') {
                text.push(' ');
                text.push_str(line);
                text.push('\n');
            }
        }
        text
    }

    /// Consume a freshly resolved checkout and translate only changed spans.
    ///
    /// # Errors
    ///
    /// Refuses every discrepancy in the header or the ordered list of anchors.
    pub fn splices(self, edited: &str) -> Result<Vec<Splice<T>>, Refusal> {
        if edited.len() > self.limit {
            return Err(Refusal::Limit);
        }
        let body = edited.strip_prefix(&self.header).ok_or(Refusal::Stale)?;
        let mut lines = body.lines().peekable();
        let mut changes = Vec::new();
        for span in self.spans {
            let (anchor, value) = lines
                .next()
                .ok_or(Refusal::Missing)?
                .split_once(' ')
                .ok_or(Refusal::Malformed)?;
            if anchor != span.anchor {
                return Err(Refusal::Ambiguous);
            }
            let mut after = value.to_owned();
            while let Some(line) = lines.next_if(|s| s.starts_with(' ')) {
                after.push('\n');
                after.push_str(line.strip_prefix(' ').ok_or(Refusal::Malformed)?);
            }
            if after != span.text {
                changes.push(Splice {
                    target: span.target,
                    before: span.text,
                    after,
                });
            }
        }
        if lines.next().is_some() {
            return Err(Refusal::Ambiguous);
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Source;
    impl Resolver for Source {
        type Target = usize;
        type Error = Refusal;
        fn refuse(reason: Refusal) -> Refusal {
            reason
        }
        fn resolve(&self, _: &str) -> Result<Vec<Span<usize>>, Refusal> {
            Ok(["a*b_ [raw]", "first\n#p1 line\n"]
                .into_iter()
                .enumerate()
                .map(|(i, s)| Span {
                    anchor: format!("#p{i}"),
                    text: s.to_owned(),
                    target: i,
                })
                .collect())
        }
    }
    #[test]
    fn verifies_every_anchor_before_returning_either_splice() {
        let view = || checkout("source", [1; 32], "section", &Source, 4096).unwrap();
        let text = view().render();
        assert!(text.contains("a*b_ [raw]"));
        assert!(view().splices(&text).unwrap().is_empty());
        let changes = view().splices(&text.replace("first", "new")).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].target, 1);
        assert_eq!(changes[0].after, "new\n#p1 line\n");
        for bad in [
            text.replace("#p1 first", "#p0 first"),
            text.replace("selection section", "selection other"),
            text.replace("#p0 a*b_ [raw]\n", ""),
            format!("{text}#extra more\n"),
        ] {
            assert!(view().splices(&bad).is_err());
        }
        assert!(
            checkout("source", [2; 32], "section", &Source, 4096)
                .unwrap()
                .splices(&text)
                .is_err()
        );
    }

    #[test]
    fn checkout_handles_unsorted_large_sets_and_rejects_non_adjacent_duplicates() {
        struct Unsorted {
            anchors: Vec<String>,
        }
        impl Resolver for Unsorted {
            type Target = usize;
            type Error = Refusal;
            fn refuse(reason: Refusal) -> Refusal {
                reason
            }
            fn resolve(&self, _: &str) -> Result<Vec<Span<usize>>, Refusal> {
                Ok(self
                    .anchors
                    .iter()
                    .enumerate()
                    .map(|(i, anchor)| Span {
                        anchor: anchor.clone(),
                        text: format!("v{i}"),
                        target: i,
                    })
                    .collect())
            }
        }
        let reversed = Unsorted {
            anchors: (0..2000).rev().map(|i| format!("#c{i}")).collect(),
        };
        let view = checkout("s", [3; 32], "all", &reversed, 1 << 20).unwrap();
        let rendered = view.render();
        assert_eq!(view.splices(&rendered).unwrap().len(), 0);

        let dup = Unsorted {
            anchors: vec!["#b".into(), "#a".into(), "#c".into(), "#b".into()],
        };
        assert_eq!(
            checkout("s", [3; 32], "all", &dup, 4096).unwrap_err(),
            Refusal::Ambiguous
        );
    }
}
