//! The `weavon.resolution` 1.0 object that each amendment clause gives.

use std::fmt;
use std::slice;

use crate::attestation;
use crate::doc_tree::{Document, Node, SourceId};
use crate::json::Json;
use crate::sha256::Digest;

/// The name of the analysis that numbers the blocks of [`Document`].
pub const SEGMENTATION_VERSION: &str = "legal-tree-1";

const LONGEST_QUOTE: usize = 512;

/// One block of one revision of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    source: SourceId,
    revision: Digest,
    block: usize,
    content: Digest,
}

impl Selection {
    pub(crate) fn new(document: &Document, node: &Node) -> Self {
        Selection {
            source: document.source().clone(),
            revision: document.digest(),
            block: node.block(),
            content: Digest::of(document.text_of(node).as_bytes()),
        }
    }

    /// Returns the locator, for example `msa.txt#b12`.
    pub fn locator(&self) -> String {
        format!("{}#b{}", self.source, self.block)
    }

    /// Returns the digest of the complete text that the block is a part of.
    pub const fn revision(&self) -> Digest {
        self.revision
    }

    /// Returns the block in `document`, when both are the same revision and
    /// the block has the same extent.
    pub fn find_in<'a>(&self, document: &'a Document) -> Option<&'a Node> {
        let node = document.nodes().get(self.block.checked_sub(1)?)?;
        (Selection::new(document, node) == *self).then_some(node)
    }

    fn revision_json(&self) -> Json {
        revision_json(&self.source, self.revision)
    }

    fn json(&self) -> Json {
        Json::Object(vec![
            ("locator", Json::text(self.locator())),
            ("revision", self.revision_json()),
            ("expected_digest", Json::text(self.content)),
        ])
    }
}

fn revision_json(source: &SourceId, digest: Digest) -> Json {
    let analysis = vec![("segmentation_version", Json::text(SEGMENTATION_VERSION))];
    Json::Object(vec![
        ("source_id", Json::text(source)),
        ("digest", Json::text(digest)),
        ("analysis", Json::Object(analysis)),
    ])
}

/// The side of a block where a new block goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertPosition {
    /// Before the block.
    Before,
    /// After the block and everything inside it.
    After,
}

/// One edit of one block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOp {
    /// Replaces the only occurrence of `find` in the block.
    ReplaceText {
        /// The block.
        at: Selection,
        /// The text to find.
        find: String,
        /// The new text.
        replace: String,
    },
    /// Adds a block next to a block.
    InsertBlock {
        /// The block that is there.
        at: Selection,
        /// The side of the new block.
        position: InsertPosition,
        /// The new block.
        content: String,
    },
    /// Replaces a block and everything inside it.
    ReplaceBlock {
        /// The block.
        at: Selection,
        /// The new content.
        content: String,
    },
    /// Removes a block and everything inside it.
    DeleteBlock {
        /// The block.
        at: Selection,
    },
}

impl EditOp {
    /// Returns the block that the edit changes.
    pub const fn target(&self) -> &Selection {
        match self {
            EditOp::ReplaceText { at, .. }
            | EditOp::InsertBlock { at, .. }
            | EditOp::ReplaceBlock { at, .. }
            | EditOp::DeleteBlock { at } => at,
        }
    }

    /// Returns the text of `document` after the edit.
    ///
    /// # Errors
    ///
    /// The document is not the revision that the edit was made for, or the
    /// block does not hold the text to find exactly one time. A text edit
    /// cannot complete a signature or attestation.
    pub fn apply(&self, document: &Document) -> Result<String, Refusal> {
        let stale = || {
            Refusal::new(
                RefusalReason::StaleRevision,
                format!(
                    "The block {} is not the one that was read.",
                    self.target().locator()
                ),
            )
        };
        let node = self.target().find_in(document).ok_or_else(stale)?;
        let edit = match self {
            EditOp::ReplaceText { find, replace, .. } => {
                if attestation::protected(&self.target().locator())
                    || attestation::protected(find)
                    || attestation::protected(replace)
                {
                    return Err(attestation::forbidden().at(self.target().clone()));
                }
                let block = document.text_of(node);
                let at = block
                    .find(find)
                    .filter(|at| !find.is_empty() && Some(*at) == block.rfind(find))
                    .ok_or_else(stale)?;
                let start = node.span().start + at;
                let range = start..start + find.len();
                if [range.start, range.end].into_iter().any(|i| {
                    document.text()[..i].ends_with('\r') && document.text()[i..].starts_with('\n')
                }) {
                    return Err(stale());
                }
                if attestation::protected_targets(document, slice::from_ref(&range)) {
                    return Err(attestation::forbidden().at(self.target().clone()));
                }
                Edit::new(range, replace.clone())
            }
            EditOp::InsertBlock {
                position, content, ..
            } => Edit::insert(document, node, *position, content),
            EditOp::ReplaceBlock { content, .. } => Edit::new(node.span(), content.clone()),
            EditOp::DeleteBlock { .. } => Edit::delete(document, node),
        };
        Ok(edit.apply_to(document.text()))
    }

    fn json(&self) -> Json {
        let at = ("at", self.target().json());
        Json::Object(match self {
            EditOp::ReplaceText { find, replace, .. } => vec![
                ("op", Json::text("replace-text")),
                at,
                ("find", Json::text(find)),
                ("replace", Json::text(replace)),
            ],
            EditOp::InsertBlock {
                position, content, ..
            } => vec![
                ("op", Json::text("insert-block")),
                at,
                (
                    "position",
                    Json::text(match position {
                        InsertPosition::Before => "before",
                        InsertPosition::After => "after",
                    }),
                ),
                ("content", Json::text(content)),
                ("format", Json::text("plain")),
            ],
            EditOp::ReplaceBlock { content, .. } => vec![
                ("op", Json::text("replace-block")),
                at,
                ("content", Json::text(content)),
                ("format", Json::text("plain")),
            ],
            EditOp::DeleteBlock { .. } => vec![("op", Json::text("delete-block")), at],
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Edit {
    pub(crate) range: std::ops::Range<usize>,
    pub(crate) with: String,
}

impl Edit {
    pub(crate) const fn new(range: std::ops::Range<usize>, with: String) -> Self {
        Edit { range, with }
    }

    pub(crate) fn insert(
        document: &Document,
        node: &Node,
        position: InsertPosition,
        content: &str,
    ) -> Self {
        let separator = document.separator();
        match position {
            InsertPosition::Before => {
                let at = node.span().start;
                Edit::new(at..at, format!("{content}{separator}"))
            }
            InsertPosition::After => {
                let at = node.span().end;
                Edit::new(at..at, format!("{separator}{content}"))
            }
        }
    }

    pub(crate) fn delete(document: &Document, node: &Node) -> Self {
        let text = document.text();
        let before = text[..node.span.start].trim_end().len();
        let next = document
            .nodes()
            .get(node.subtree_end)
            .map(|next| next.span.start);
        let range = match next {
            Some(next) if before == 0 => node.span.start..next,
            _ => before..node.span.end,
        };
        Edit::new(range, String::new())
    }

    fn apply_to(&self, text: &str) -> String {
        [
            &text[..self.range.start],
            &self.with,
            &text[self.range.end..],
        ]
        .concat()
    }
}

/// The rule that found the evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// The address in the amendment matches one block.
    StructuralPath,
    /// The heading in the amendment matches one block.
    HeadingTitle,
    /// The quoted text occurs in the place that the amendment names.
    QuotedText,
    /// The caller selected one of the candidates of a question.
    CallerChoice,
    /// The clause of the amendment that asks for the change.
    AmendmentClause,
}

impl Rule {
    const fn id(self) -> &'static str {
        match self {
            Rule::StructuralPath => "current.structural_path",
            Rule::HeadingTitle => "current.heading_title",
            Rule::QuotedText => "current.quoted_text",
            Rule::CallerChoice => "current.caller_choice",
            Rule::AmendmentClause => "current.amendment_clause",
        }
    }
}

/// A verbatim quote that shows why a rule matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The block that holds the quote.
    pub at: Selection,
    /// The rule that matched.
    pub rule: Rule,
    /// The text at `at`, of at most 512 characters.
    pub quote: String,
    /// A short context.
    pub note: String,
}

impl Evidence {
    pub(crate) fn new(at: Selection, rule: Rule, text: &str, note: String) -> Self {
        let quote = text.chars().take(LONGEST_QUOTE).collect();
        Evidence {
            at,
            rule,
            quote,
            note,
        }
    }

    fn json(&self) -> Json {
        Json::Object(vec![
            ("at", self.at.json()),
            ("rule", Json::text(self.rule.id())),
            ("quote_excerpt", Json::text(&self.quote)),
            ("source_digest", Json::text(self.at.revision)),
            ("note", Json::text(&self.note)),
        ])
    }
}

/// One edit with the block and the clause that justify it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenEdit {
    /// The edit.
    pub op: EditOp,
    /// The evidence in the text that changes.
    pub target: Evidence,
    /// The evidence in the amendment.
    pub clause: Evidence,
}

impl ProvenEdit {
    fn evidence_json(&self) -> Json {
        Json::Array(vec![self.target.json(), self.clause.json()])
    }
}

/// One answer to a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The address of the target, which is the value for
    /// [`Instruction::choice`](crate::Instruction::choice).
    pub id: String,
    /// What the candidate changes.
    pub summary: String,
    /// The edit that runs when the caller selects the candidate.
    pub edit: ProvenEdit,
}

/// The cause of a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RefusalReason {
    /// More than one place matches, or the extent of the place is uncertain.
    AmbiguousMatch,
    /// No place or quote matches, or the text cannot take the instruction.
    NoMatch,
    /// The text is not the revision that was read.
    StaleRevision,
    /// An amendment, or the new text of an instruction, is not there.
    MissingRequiredSource,
    /// The dates, numbers or citations of the amendments are not in order.
    OutOfOrderAmendment,
    /// Only a person can complete this signature or attestation.
    SignatureOrAttestationForbidden,
}

impl RefusalReason {
    /// Returns the `E_` code.
    pub const fn error_code(self) -> &'static str {
        match self {
            RefusalReason::AmbiguousMatch => "E_AMBIGUOUS",
            RefusalReason::NoMatch => "E_NO_MATCH",
            RefusalReason::StaleRevision => "E_ADDRESS_STALE",
            RefusalReason::MissingRequiredSource => "E_SOURCE_MISSING",
            RefusalReason::OutOfOrderAmendment => "E_AMENDMENT_ORDER",
            RefusalReason::SignatureOrAttestationForbidden => "E_SIGNATURE_FORBIDDEN",
        }
    }

    const fn name(self) -> &'static str {
        match self {
            RefusalReason::AmbiguousMatch => "ambiguous_match",
            RefusalReason::NoMatch => "no_match",
            RefusalReason::StaleRevision => "stale_revision",
            RefusalReason::MissingRequiredSource => "missing_required_source",
            RefusalReason::OutOfOrderAmendment => "out_of_order_amendment",
            RefusalReason::SignatureOrAttestationForbidden => "signature_or_attestation_forbidden",
        }
    }
}

/// Why an instruction did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The cause.
    pub reason: RefusalReason,
    /// One or two sentences for a person.
    pub message: String,
    /// The block where the search looked.
    pub at: Option<Box<Selection>>,
    /// The places that compete, for example each occurrence of a quote.
    pub related: Vec<Selection>,
    /// What the caller can do.
    pub fix: Option<String>,
}

impl Refusal {
    pub(crate) fn new(reason: RefusalReason, message: impl Into<String>) -> Self {
        Refusal {
            reason,
            message: message.into(),
            at: None,
            related: Vec::new(),
            fix: None,
        }
    }

    pub(crate) fn at(mut self, at: Selection) -> Self {
        self.at.get_or_insert(Box::new(at));
        self
    }

    pub(crate) fn related(mut self, related: Vec<Selection>) -> Self {
        self.related = related;
        self
    }

    pub(crate) fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason.error_code(), self.message)
    }
}

impl std::error::Error for Refusal {}

/// What one instruction resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Exactly one edit does what the clause says.
    Unique(Box<ProvenEdit>),
    /// The caller must select one candidate.
    Ask {
        /// The question.
        prompt: String,
        /// The answers. There is at least one.
        candidates: Vec<Candidate>,
    },
    /// Nothing changes.
    Refused(Refusal),
}

/// One `weavon.resolution` object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    /// The instruction, or the amendment when its place in the chain is wrong.
    pub request_id: String,
    /// The result.
    pub outcome: Outcome,
}

impl Resolution {
    /// Returns the object as one line of JSON.
    pub fn to_json(&self) -> String {
        let outcome = match self.outcome {
            Outcome::Unique(_) => "unique",
            Outcome::Ask { .. } => "ask",
            Outcome::Refused(_) => "refused",
        };
        let mut fields = vec![
            ("schema", Json::text("weavon.resolution")),
            ("schema_version", Json::text("1.0")),
            ("outcome", Json::text(outcome)),
            ("command", Json::text("current")),
        ];
        if !self.request_id.is_empty() {
            fields.push(("request_id", Json::text(&self.request_id)));
        }
        match &self.outcome {
            Outcome::Unique(edit) => {
                let revisions = [edit.op.target(), &edit.clause.at];
                fields.extend([
                    ("op", edit.op.json()),
                    ("evidence", edit.evidence_json()),
                    (
                        "preconditions",
                        Json::Array(revisions.map(|at| at.revision_json()).into()),
                    ),
                ]);
            }
            Outcome::Ask { prompt, candidates } => fields.extend(ask_fields(prompt, candidates)),
            Outcome::Refused(refusal) => fields.extend(refusal_fields(refusal)),
        }
        Json::Object(fields).to_string()
    }
}

fn ask_fields(prompt: &str, candidates: &[Candidate]) -> [(&'static str, Json); 3] {
    let code = match candidates {
        [_] => "unverified_binding",
        _ => "multiple_matches",
    };
    let candidates_json = candidates.iter().map(|candidate| {
        let mut fields = vec![
            ("candidate_id", Json::text(&candidate.id)),
            ("summary", Json::text(&candidate.summary)),
            ("op", candidate.edit.op.json()),
            ("evidence", candidate.edit.evidence_json()),
        ];
        let others: Vec<Json> = candidates
            .iter()
            .filter(|other| other.id != candidate.id)
            .map(|other| Json::text(&other.id))
            .collect();
        if !others.is_empty() {
            fields.push(("conflicts_with", Json::Array(others)));
        }
        Json::Object(fields)
    });
    [
        ("prompt", Json::text(prompt)),
        ("ambiguity_code", Json::text(code)),
        ("candidates", Json::Array(candidates_json.collect())),
    ]
}

fn refusal_fields(refusal: &Refusal) -> Vec<(&'static str, Json)> {
    let mut fields = vec![
        ("reason", Json::text(refusal.reason.name())),
        ("error_code", Json::text(refusal.reason.error_code())),
        ("message", Json::text(&refusal.message)),
    ];
    if let Some(at) = &refusal.at {
        fields.push(("at", at.json()));
    }
    if !refusal.related.is_empty() {
        let related = refusal.related.iter().map(Selection::json).collect();
        fields.push(("related_selections", Json::Array(related)));
    }
    if let Some(fix) = &refusal.fix {
        fields.push(("fix", Json::Object(vec![("text", Json::text(fix))])));
    }
    fields
}
