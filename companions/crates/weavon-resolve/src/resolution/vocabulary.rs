use crate::json::{Fields, Json};
use crate::names::{NonEmptyText, wire_enum};

wire_enum! {
    /// The cause of a refusal. Each cause has one diagnostic code.
    #[non_exhaustive]
    pub enum RefusalReason {
        /// Two or more targets, clauses or records match.
        AmbiguousMatch => "ambiguous_match",
        /// No target, quote or record matches.
        NoMatch => "no_match",
        /// The target is a signature line, an initials box or a notary block.
        SignatureOrAttestationForbidden => "signature_or_attestation_forbidden",
        /// The target is a consent or a statement that a person must make.
        AttestationRequired => "attestation_required",
        /// A policy does not allow the operation.
        PolicyDenied => "policy_denied",
        /// The file changed after the read.
        StaleRevision => "stale_revision",
        /// The workbook has no trusted cached result.
        StaleCache => "stale_cache",
        /// The formula evaluator reached its limit.
        FormulaBudgetExhausted => "formula_budget_exhausted",
        /// The workbook has a formula that the evaluator cannot compute.
        UnevaluatedFormula => "unevaluated_formula",
        /// A required input document or record is missing.
        MissingRequiredSource => "missing_required_source",
        /// An amendment conflicts with the history of the document.
        OutOfOrderAmendment => "out_of_order_amendment",
        /// A numeric link can match by chance too often.
        ChanceRateTooHigh => "chance_rate_too_high",
    }
}

impl RefusalReason {
    /// Returns the diagnostic code of the cause.
    pub const fn error_code(self) -> &'static str {
        match self {
            Self::AmbiguousMatch => "E_AMBIGUOUS",
            Self::NoMatch => "E_NO_MATCH",
            Self::SignatureOrAttestationForbidden => "E_SIGNATURE_FORBIDDEN",
            Self::AttestationRequired => "E_ATTESTATION_REQUIRED",
            Self::PolicyDenied => "E_POLICY_DENIED",
            Self::StaleRevision => "E_ADDRESS_STALE",
            Self::StaleCache => "E_STALE_CACHE",
            Self::FormulaBudgetExhausted => "E_FORMULA_BUDGET",
            Self::UnevaluatedFormula => "E_FORMULA_UNEVALUATED",
            Self::MissingRequiredSource => "E_SOURCE_MISSING",
            Self::OutOfOrderAmendment => "E_AMENDMENT_ORDER",
            Self::ChanceRateTooHigh => "E_CHANCE_RATE",
        }
    }
}

wire_enum! {
    /// The cause of a question to the caller.
    pub enum AmbiguityCode {
        /// Two or more candidates match.
        MultipleMatches => "multiple_matches",
        /// Two people changed the same part.
        ConcurrentEdit => "concurrent_edit",
        /// One candidate matches, but the match has no proof.
        UnverifiedBinding => "unverified_binding",
        /// The snapshot is older than the file.
        StaleSnapshot => "stale_snapshot",
        /// A numeric relation is not proven yet.
        CandidateRelation => "candidate_relation",
    }
}

wire_enum! {
    /// The command that made a resolution.
    pub enum CommandKind {
        /// `fill`
        Fill => "fill",
        /// `again`
        Again => "again",
        /// `current`
        Current => "current",
        /// The recovery of review edits.
        PullBack => "pull_back",
        /// The calculation of a workbook.
        XlsxCalc => "xlsx_calc",
        /// The propagation of a number to its other places.
        Propagate => "propagate",
    }
}

wire_enum! {
    /// The source format of the content of a block edit.
    pub enum SourceBlockFormat {
        /// Plain text.
        Plain => "plain",
        /// Markdown.
        Markdown => "markdown",
        /// Typst.
        Typst => "typst",
        /// LaTeX.
        Latex => "latex",
        /// Org.
        Org => "org",
        /// reStructuredText.
        Rst => "rst",
        /// HTML.
        Html => "html",
        /// Djot.
        Djot => "djot",
        /// AsciiDoc.
        Asciidoc => "asciidoc",
        /// XML.
        Xml => "xml",
    }
}

wire_enum! {
    /// The kind of a block of the document tree.
    pub enum BlockKind {
        /// Text that is not a paragraph.
        Plain => "plain",
        /// A paragraph.
        Para => "para",
        /// Lines whose breaks are kept.
        LineBlock => "line_block",
        /// A code block.
        CodeBlock => "code_block",
        /// Content for one output format.
        RawBlock => "raw_block",
        /// A block quote.
        Blockquote => "blockquote",
        /// A numbered list.
        OrderedList => "ordered_list",
        /// A bullet list.
        BulletList => "bullet_list",
        /// A list of terms and definitions.
        DefinitionList => "definition_list",
        /// A heading.
        Heading => "heading",
        /// A horizontal rule.
        HorizontalRule => "horizontal_rule",
        /// A table.
        Table => "table",
        /// A figure.
        Figure => "figure",
        /// A generic container.
        Div => "div",
    }
}

impl BlockKind {
    /// Returns whether the white space of the block is part of its content.
    pub const fn is_verbatim(self) -> bool {
        matches!(self, BlockKind::CodeBlock | BlockKind::RawBlock)
    }
}

/// A correction that the caller can make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticFix {
    /// An instruction for a person.
    Advice {
        /// The instruction.
        text: NonEmptyText,
    },
    /// A replacement of the text at the place of the refusal.
    Edit {
        /// The instruction.
        text: NonEmptyText,
        /// The new text.
        replace: String,
    },
    /// A replacement of a command argument.
    Argument {
        /// The instruction.
        text: NonEmptyText,
        /// The argument that was given.
        from: NonEmptyText,
        /// The argument to give.
        to: NonEmptyText,
    },
}

impl DiagnosticFix {
    pub(super) fn json(&self) -> Json {
        let base = |text| Fields::default().with("text", Json::text(text));
        let fields = match self {
            DiagnosticFix::Advice { text } => base(text),
            DiagnosticFix::Edit { text, replace } => base(text)
                .with("kind", Json::text("edit"))
                .with("replace", Json::text(replace)),
            DiagnosticFix::Argument { text, from, to } => base(text)
                .with("kind", Json::text("argument"))
                .with("from", Json::text(from))
                .with("to", Json::text(to)),
        };
        fields.object()
    }
}
