//! Checks written output for text that the redaction missed.

use crate::Result;
use crate::shared::str_range;

use super::reading::{any_reading, plain_text};
use super::secrets::assignment_parts;
use super::terms::Terms;
use super::{CATEGORY_COUNT, CATEGORY_NAMES, Category, RedactOptions, RedactionLeak, Scrubber};

const INCOMPLETE: &str =
    "Redaction verification pattern work budget was exceeded; audit is incomplete.";

/// Independent post-write verifier that scans written output text and metadata
/// against the active [`RedactOptions`] and previously redacted literal tokens.
pub struct RedactionVerifier {
    detector: Scrubber,
    redacted_tokens: Terms,
    removed_metadata: Terms,
}

impl RedactionVerifier {
    #[doc(hidden)]
    pub fn keeps_token(value: &str) -> bool {
        plain_text(value).trim().chars().nth(2).is_some()
    }

    /// Compiles detectors and token tries for verifying redacted outputs.
    /// A harvested token or metadata value needs three characters after
    /// normalization. Explicit terms can match a single visible character.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Option`](crate::Error::Option) if any pattern in `options.patterns` is invalid
    /// or a term in `options.terms` is empty.
    pub fn new(
        options: &RedactOptions,
        redacted_tokens: &[String],
        removed_metadata_values: &[String],
    ) -> Result<Self> {
        let values = |values: &[String], insensitive| {
            let kept = values
                .iter()
                .filter(|value| Self::keeps_token(value) && !is_placeholder(value));
            Terms::new(kept, insensitive)
        };
        Ok(Self {
            detector: Scrubber::new(options)?,
            redacted_tokens: values(redacted_tokens, options.case_insensitive),
            removed_metadata: values(removed_metadata_values, true),
        })
    }

    /// Returns `true` when metadata scrubbing is active for these options.
    pub fn scrubs_metadata(&self) -> bool {
        self.detector.scrubs_metadata()
    }

    /// Returns `true` if pattern verification exhausted its work budget.
    pub fn budget_exceeded(&self) -> bool {
        self.detector.exceeded
    }

    /// Scans `text` from `location` for any surviving sensitive patterns or
    /// previously redacted tokens, appending findings to `leaks`.
    pub fn scan_text(&mut self, location: &str, text: &str, leaks: &mut Vec<RedactionLeak>) {
        if text.is_empty() {
            return;
        }
        if self.detector.exceeded {
            push_leak(
                leaks,
                location,
                "VERIFIER_INCOMPLETE",
                INCOMPLETE.to_owned(),
            );
            return;
        }
        // Each text has its own context for a secret key of AWS.
        self.detector.saw_aws_secret_context = false;
        let mut pending = self.detector.hits(text);
        let mut hits = Vec::new();
        while let Some((start, end, category)) = pending.pop() {
            // In written markup, a key and the next element can look like
            // one assignment, for example `secret: ![logo](u?token=x)` or
            // `secret: <img src="u">`. The redactor reads the key and the
            // element as different nodes. An assignment value that starts
            // with markup or holds a placeholder is thus not a secret, and
            // only the value is checked again.
            let value = matches!(category, Category::Secret)
                .then(|| assignment_parts(str_range(text, start, end)))
                .flatten()
                .filter(|&(value, length)| {
                    let value = str_range(text, start + value, end);
                    length == end - start
                        && (value.starts_with(['<', '[', '!']) || self.has_placeholder(value))
                });
            match value {
                Some((value, _)) => {
                    let inner = start + value;
                    pending.extend(
                        self.detector
                            .hits(str_range(text, inner, end))
                            .into_iter()
                            .map(|(s, e, c)| (inner + s, inner + e, c)),
                    );
                }
                None => hits.push((start, end, category)),
            }
        }
        weavon_ast::SortCold::sort_cold_by_key(hits.as_mut_slice(), |hit| hit.0);
        if self.detector.exceeded {
            push_leak(
                leaks,
                location,
                "VERIFIER_INCOMPLETE",
                INCOMPLETE.to_owned(),
            );
        }

        let mut reported = [false; CATEGORY_COUNT];
        for (start, end, category) in hits {
            let matched = str_range(text, start, end);
            if is_placeholder(matched) {
                continue;
            }
            if !reported[category as usize] {
                reported[category as usize] = true;
                let cat_name = category.name();
                let detail =
                    weavon_ast::join_text!("Detected unredacted ", cat_name, " match in output.");
                push_leak(leaks, location, cat_name, detail);
            }
        }

        if !reported[Category::Term as usize] && holds(&self.redacted_tokens, text) {
            let detail = "Previously redacted token survived in output.";
            push_leak(leaks, location, "REDACTED_TOKEN", detail.to_owned());
        }
    }

    /// Returns `true` when `text` holds a placeholder: `[REDACTED`, also
    /// with a Markdown escape or a category, or the `--replacement` text.
    fn has_placeholder(&self, text: &str) -> bool {
        text.contains("[REDACTED")
            || self
                .detector
                .options
                .replacement
                .as_deref()
                .is_some_and(|replacement| !replacement.is_empty() && text.contains(replacement))
    }

    /// Scans metadata text (such as PDF `/Info`, XMP, or DOCX `docProps/*.xml`)
    /// for both general sensitive patterns and stripped metadata values.
    pub fn scan_metadata_text(
        &mut self,
        location: &str,
        text: &str,
        leaks: &mut Vec<RedactionLeak>,
    ) {
        self.scan_text(location, text, leaks);
        if self.scrubs_metadata() && holds(&self.removed_metadata, text) {
            let detail = "Stripped metadata value survived in output metadata.";
            push_leak(leaks, location, "METADATA", detail.to_owned());
        }
    }
}

#[inline(never)]
fn push_leak(leaks: &mut Vec<RedactionLeak>, location: &str, category: &str, detail: String) {
    leaks.push(RedactionLeak {
        location: location.to_owned(),
        category: category.to_owned(),
        detail,
    });
}

fn holds(terms: &Terms, text: &str) -> bool {
    if terms.is_empty() {
        return false;
    }
    let mut longest = Vec::new();
    terms.matches(text, &mut longest);
    !longest.is_empty()
        || any_reading(text, &mut |reading, _| {
            terms.matches(reading, &mut longest);
            !longest.is_empty()
        })
}

fn is_placeholder(text: &str) -> bool {
    text == "[REDACTED]"
        || text
            .strip_prefix("[REDACTED:")
            .and_then(|rest| rest.strip_suffix(']'))
            .is_some_and(|name| CATEGORY_NAMES.split(' ').any(|c| c == name))
}
