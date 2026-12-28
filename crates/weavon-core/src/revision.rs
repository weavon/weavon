//! The revisions, selections and receipts of an edit.
//!
//! A [`Revision`] names one state of a source by the digest of its bytes
//! and by the analysis that numbered its pages and blocks. A [`Selection`]
//! names one part of a revision. A [`Receipt`] tells what an edit changed
//! from a base revision to a result revision.

use std::fmt;
use std::str::FromStr;

use crate::json::Json;
use crate::locator::Locator;

/// A SHA-256 digest. It prints as 64 lowercase hexadecimal digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256Digest([u8; 32]);

impl Sha256Digest {
    /// Returns the digest with the bytes `bytes`.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Sha256Digest(bytes)
    }

    /// Returns the SHA-256 digest of `data`.
    pub fn of(data: &[u8]) -> Self {
        Sha256Digest(crate::shared::sha256(data))
    }

    /// Returns the bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sha256Digest({self})")
    }
}

impl FromStr for Sha256Digest {
    type Err = ParseDigestError;

    /// Reads 64 lowercase hexadecimal digits.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let digits = text.as_bytes();
        if digits.len() != 64 {
            return Err(ParseDigestError(()));
        }
        let mut bytes = [0u8; 32];
        for (byte, &[high, low]) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
            *byte = hex_digit(high)? << 4 | hex_digit(low)?;
        }
        Ok(Sha256Digest(bytes))
    }
}

fn hex_digit(digit: u8) -> Result<u8, ParseDigestError> {
    match digit {
        b'0'..=b'9' => Ok(digit - b'0'),
        b'a'..=b'f' => Ok(digit - b'a' + 10),
        _ => Err(ParseDigestError(())),
    }
}

/// A text that is not 64 lowercase hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseDigestError(());

impl fmt::Display for ParseDigestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("A SHA-256 digest is 64 lowercase hexadecimal digits")
    }
}

impl std::error::Error for ParseDigestError {}

/// The analysis that gave the page and block numbers of a revision.
///
/// The same bytes give different numbers with a different block division,
/// layout or recognition model. Set `fingerprint` for each setting other
/// than the block division that changes the numbers, so that two analyses
/// with different settings are not equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AnalysisId {
    /// The version of the block division, the `segmentation_version` of
    /// `docs/adr/0003-stability.md`.
    pub segmentation_version: String,
    /// The digest of the other settings that change the numbers, for
    /// example the fonts of a layout or a text recognition model.
    pub fingerprint: Option<Sha256Digest>,
}

impl AnalysisId {
    /// Returns the analysis of the block division `segmentation_version`,
    /// with no other setting.
    pub fn new(segmentation_version: impl Into<String>) -> Self {
        AnalysisId {
            segmentation_version: segmentation_version.into(),
            fingerprint: None,
        }
    }

    /// Sets the digest of the other settings.
    #[must_use]
    pub fn with_fingerprint(mut self, fingerprint: Sha256Digest) -> Self {
        self.fingerprint = Some(fingerprint);
        self
    }

    fn json(&self) -> Json {
        let mut fields = vec![(
            "segmentation_version",
            Json::string(&self.segmentation_version),
        )];
        if let Some(fingerprint) = &self.fingerprint {
            fields.push(("fingerprint", Json::String(fingerprint.to_string())));
        }
        Json::Object(fields)
    }
}

/// One state of a source.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Revision {
    /// The identifier of the source, for example its path.
    pub source_id: String,
    /// The digest of the bytes of the source.
    pub digest: Sha256Digest,
    /// The analysis that numbered the pages and blocks.
    pub analysis: AnalysisId,
}

impl Revision {
    /// Returns the revision of the source `source_id` with the bytes of
    /// `digest`, as `analysis` numbers it.
    pub fn new(source_id: impl Into<String>, digest: Sha256Digest, analysis: AnalysisId) -> Self {
        Revision {
            source_id: source_id.into(),
            digest,
            analysis,
        }
    }

    fn json(&self) -> Json {
        Json::Object(vec![
            ("source_id", Json::string(&self.source_id)),
            ("digest", Json::String(self.digest.to_string())),
            ("analysis", self.analysis.json()),
        ])
    }
}

/// One part of one revision.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Selection {
    /// The revision.
    pub revision: Revision,
    /// The part, as the analysis of the revision numbers it.
    pub locator: Locator,
    /// The digest of the content of the part when it was selected. An edit
    /// must refuse the selection when the part has a different digest.
    pub expected_digest: Option<Sha256Digest>,
}

impl Selection {
    /// Returns the part `locator` of `revision`, with no expected digest.
    pub fn new(revision: Revision, locator: Locator) -> Self {
        Selection {
            revision,
            locator,
            expected_digest: None,
        }
    }

    /// Sets the digest that the content of the part must have.
    #[must_use]
    pub fn with_expected_digest(mut self, digest: Sha256Digest) -> Self {
        self.expected_digest = Some(digest);
        self
    }
}

/// A part that an edit did not change, but whose locator changed, for
/// example a block after an inserted block.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AddressMove {
    /// The locator in the base revision.
    pub old: Locator,
    /// The locator in the result revision.
    pub new: Locator,
}

impl AddressMove {
    /// Returns the move from `old` to `new`.
    pub fn new(old: Locator, new: Locator) -> Self {
        AddressMove { old, new }
    }

    fn json(&self) -> Json {
        Json::Object(vec![
            ("old", Json::String(self.old.to_string())),
            ("new", Json::String(self.new.to_string())),
        ])
    }
}

/// One part that an edit changed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EditChange {
    /// The edit replaced the content of a part.
    Replaced {
        /// The part in the base revision.
        locator: Locator,
        /// The digest of the content before the edit.
        before: Sha256Digest,
        /// The digest of the content after the edit.
        after: Sha256Digest,
    },
    /// The edit added a part.
    Inserted {
        /// The part in the result revision.
        locator: Locator,
        /// The digest of the new content.
        after: Sha256Digest,
    },
    /// The edit removed a part.
    Removed {
        /// The part in the base revision.
        locator: Locator,
        /// The digest of the content that the edit removed.
        before: Sha256Digest,
    },
}

impl EditChange {
    fn json(&self) -> Json {
        let digest = |digest: &Sha256Digest| Json::String(digest.to_string());
        let address = |locator: &Locator| Json::String(locator.to_string());
        Json::Object(match self {
            EditChange::Replaced {
                locator,
                before,
                after,
            } => vec![
                ("change", Json::string("replace")),
                ("address", address(locator)),
                ("before", digest(before)),
                ("after", digest(after)),
            ],
            EditChange::Inserted { locator, after } => vec![
                ("change", Json::string("insert")),
                ("address", address(locator)),
                ("after", digest(after)),
            ],
            EditChange::Removed { locator, before } => vec![
                ("change", Json::string("remove")),
                ("address", address(locator)),
                ("before", digest(before)),
            ],
        })
    }
}

/// What an edit changed, from a base revision to a result revision.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Receipt {
    /// The revision that the edit read.
    pub base: Revision,
    /// The revision that the edit wrote.
    pub result: Revision,
    /// The changed parts, in the order of the edit.
    pub changes: Vec<EditChange>,
    /// The parts with a new locator, in the order of the edit.
    pub moves: Vec<AddressMove>,
}

impl Receipt {
    /// Returns the receipt of an edit from `base` to `result`, with no
    /// change and no move.
    pub fn new(base: Revision, result: Revision) -> Self {
        Receipt {
            base,
            result,
            changes: Vec::new(),
            moves: Vec::new(),
        }
    }

    /// Returns the changes as a JSON array in application order.
    pub fn changes_json(&self) -> String {
        Json::Array(self.changes.iter().map(EditChange::json).collect()).render_line()
    }

    /// Writes the receipt as one JSON object on one line, with a final
    /// newline.
    ///
    /// The object has the keys `schema` (`"weavon.receipt"`),
    /// `schema_version` (`"1.0"`), `base`, `result`, `changes` and `moves`,
    /// in this order. A revision has `source_id`, `digest` and `analysis`.
    /// An analysis has `segmentation_version`, and `fingerprint` only when
    /// it has one. A change has `change` (`"replace"`, `"insert"` or
    /// `"remove"`), `address`, and `before`, `after` or both. A move has
    /// `old` and `new`. The same receipt always gives the same bytes.
    pub fn to_json(&self) -> String {
        Json::Object(vec![
            ("schema", Json::string("weavon.receipt")),
            ("schema_version", Json::string("1.0")),
            ("base", self.base.json()),
            ("result", self.result.json()),
            (
                "changes",
                Json::Array(self.changes.iter().map(EditChange::json).collect()),
            ),
            (
                "moves",
                Json::Array(self.moves.iter().map(AddressMove::json).collect()),
            ),
        ])
        .render_line()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn a_digest_prints_and_reads_64_lowercase_hexadecimal_digits() {
        let digest = Sha256Digest::of(b"abc");
        assert_eq!(digest.to_string(), ABC);
        assert_eq!(ABC.parse::<Sha256Digest>(), Ok(digest));
        assert_eq!(format!("{digest:?}"), format!("Sha256Digest({ABC})"));
        for bad in [
            ABC[..63].to_owned(),
            format!("{ABC}0"),
            ABC.to_uppercase(),
            ABC.replacen('b', "g", 1),
            ABC.replacen("ba", "é", 1),
            String::new(),
        ] {
            assert!(bad.parse::<Sha256Digest>().is_err(), "{bad}");
        }
    }

    #[test]
    fn analyses_with_different_settings_are_different() {
        let plain = AnalysisId::new("1");
        let laid_out = AnalysisId::new("1").with_fingerprint(Sha256Digest::of(b"fonts a"));
        let other_fonts = AnalysisId::new("1").with_fingerprint(Sha256Digest::of(b"fonts b"));
        assert_ne!(plain, laid_out);
        assert_ne!(laid_out, other_fonts);
        assert_ne!(AnalysisId::new("1"), AnalysisId::new("2"));
        let digest = Sha256Digest::of(b"same bytes");
        assert_ne!(
            Revision::new("a.pdf", digest, plain),
            Revision::new("a.pdf", digest, laid_out)
        );
    }

    #[test]
    fn a_receipt_writes_the_same_json_each_time() {
        let locator = |text: &str| text.parse::<Locator>().unwrap();
        let before = Sha256Digest::of(b"before");
        let after = Sha256Digest::of(b"after");
        let base = Revision::new("notes.md", Sha256Digest::of(b"v1"), AnalysisId::new("1"));
        let result = Revision::new(
            "notes.md",
            Sha256Digest::of(b"v2"),
            AnalysisId::new("1").with_fingerprint(Sha256Digest::of(b"abc")),
        );
        let mut receipt = Receipt::new(base.clone(), result.clone());
        receipt.changes = vec![
            EditChange::Replaced {
                locator: locator("notes.md#b2"),
                before,
                after,
            },
            EditChange::Inserted {
                locator: locator("notes.md#b3"),
                after,
            },
            EditChange::Removed {
                locator: locator("notes%23.md#b9"),
                before,
            },
        ];
        receipt.moves = vec![AddressMove::new(
            locator("notes.md#b3"),
            locator("notes.md#b4"),
        )];
        let expected = format!(
            concat!(
                r#"{{"schema":"weavon.receipt","schema_version":"1.0","#,
                r#""base":{{"source_id":"notes.md","digest":"{v1}","analysis":{{"segmentation_version":"1"}}}},"#,
                r#""result":{{"source_id":"notes.md","digest":"{v2}","analysis":{{"segmentation_version":"1","fingerprint":"{abc}"}}}},"#,
                r#""changes":[{{"change":"replace","address":"notes.md#b2","before":"{before}","after":"{after}"}},"#,
                r#"{{"change":"insert","address":"notes.md#b3","after":"{after}"}},"#,
                r#"{{"change":"remove","address":"notes%23.md#b9","before":"{before}"}}],"#,
                r#""moves":[{{"old":"notes.md#b3","new":"notes.md#b4"}}]}}"#,
                "\n"
            ),
            v1 = Sha256Digest::of(b"v1"),
            v2 = Sha256Digest::of(b"v2"),
            abc = ABC,
            before = before,
            after = after,
        );
        assert_eq!(receipt.to_json(), expected);
        serde_json::from_str::<serde_json::Value>(&expected).unwrap();
        assert_eq!(receipt.to_json(), receipt.clone().to_json());
        assert_eq!(
            Receipt::new(base, result).to_json().matches("[]").count(),
            2
        );
    }

    #[test]
    fn a_receipt_escapes_quotes_backslashes_and_control_characters() {
        let source_id = "a\"b\\c\u{0}\u{1f}\u{80}\u{9f}\n.md";
        let segmentation_version = "v\"1\\\u{1b}\u{85}";
        let digest = Sha256Digest::of(b"v1");
        let revision = Revision::new(source_id, digest, AnalysisId::new(segmentation_version));
        let text = Receipt::new(revision.clone(), revision).to_json();
        let revision_json = format!(
            r#"{{"source_id":"a\"b\\c\u0000\u001f\u0080\u009f\n.md","digest":"{digest}","analysis":{{"segmentation_version":"v\"1\\\u001b\u0085"}}}}"#
        );
        assert_eq!(
            text,
            format!(
                r#"{{"schema":"weavon.receipt","schema_version":"1.0","base":{revision_json},"result":{revision_json},"changes":[],"moves":[]}}"#
            ) + "\n"
        );
        let root: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(root["base"]["source_id"], source_id);
        assert_eq!(
            root["result"]["analysis"]["segmentation_version"],
            segmentation_version
        );
    }
}
