//! The closed RFC 7 certificate and the replay of its witness.
//!
//! [`Certificate::decode`] checks only the JSON shape. A decoded certificate is
//! still a proposal until [`Certificate::replay`] recomputes its claim.

use crate::{
    Buf, D, Error, R, V,
    arithmetic::{BigRational, Fraction},
    cost::{Join, TooFull},
    grammar::{
        certificate_id, day, item_id, require, rounds, row_id, rule_id, semver, single_line,
        unique, variable,
    },
    json::{
        self, Decimals, Emit, Fields, Writer, canonical, closed, count, decimal, fraction, items,
    },
    ledger::Ledger,
    norm::{Branch, Dual, Inequality, Var, farkas, split},
};
use weavon_base::{
    BudgetError, Fuel,
    json::{JsonRef, JsonValue},
};

macro_rules! names {
    ($($(#[$doc:meta])* $kind:ident {
        $($(#[$note:meta])* $name:ident = $text:literal),* $(,)?
    })*) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $kind { $($(#[$note])* $name),* }
        impl $kind {
            pub const ALL: &[Self] = &[$(Self::$name),*];
            pub const fn name(self) -> &'static str {
                match self { $(Self::$name => $text),* }
            }
            pub(crate) fn read(node: weavon_base::json::JsonRef<'_>) -> $crate::R<Self> {
                let text = $crate::json::text(node)?;
                let mut all = Self::ALL.iter().copied();
                all.find(|x| x.name() == text).ok_or($crate::Error::Syntax)
            }
        }
        impl $crate::json::Emit for $kind {
            fn emit(&self, w: &mut $crate::json::Writer<'_>) -> $crate::R<()> {
                w.item(self.name())
            }
        }
    )*};
}
pub(crate) use names;

names! {
    /// Version 1.1 adds only the glyph claim.
    Version { V1_0 = "1.0", V1_1 = "1.1" }
    ClaimKind {
        FaithfulRedaction = "faithful_redaction",
        MergeConservesEdits = "merge_conserves_edits",
        SafeOutput = "safe_output",
        ContentPreserved = "content_preserved",
        LayoutOptimum = "layout_optimum",
        LayoutTooFull = "layout_too_full",
        NormClash = "norm_clash",
        NormImpossible = "norm_impossible",
        NoNormClash = "no_norm_clash",
        FigureCover = "figure_cover",
        InverseTypesetFeasible = "inverse_typeset_feasible",
        AllDependentsAccounted = "all_dependents_accounted",
        PdfProfileConformance = "pdf_profile_conformance",
        TexDualOutputAligned = "tex_dual_output_aligned",
        GlyphMappingEvidence = "glyph_mapping_evidence",
    }
    CoverageUnit {
        Word = "word",
        Edit = "edit",
        Byte = "byte",
        Page = "page",
        Norm = "norm",
        ContextClass = "context_class",
        Atom = "atom",
        Dependent = "dependent",
        Rule = "rule",
        Formula = "formula",
        Glyph = "glyph",
    }
    InapplicableReason {
        EmptyPopulation = "empty_population",
        NoApplicableNorms = "no_applicable_norms",
        NoFiguresPresent = "no_figures_present",
        NoDependentQuantities = "no_dependent_quantities",
        NoEditableAtoms = "no_editable_atoms",
        FeatureAbsentInInput = "feature_absent_in_input",
    }
    ArtifactSchema {
        Disclosure = "weavon.disclosure",
        DisarmReport = "weavon.disarm_report",
        PdfProfile = "weavon.pdf_profile",
        NormGraph = "weavon.norm_graph",
        MergeReport = "weavon.merge_report",
        LivingGraph = "weavon.living_graph",
        Layout = "weavon.layout",
        Recovered = "weavon.recovered",
        PageDiff = "weavon.page_diff",
        GlyphEvidence = "weavon.glyph_evidence",
    }
}

const REDACTION_ROLES: [&str; 7] = [
    "commitment_root",
    "issuer_registration",
    "issuer_public_key",
    "signer_public_key",
    "disclosure_policy",
    "template_schema",
    "zk_verification_key",
];

/// The checker's answer. No certificate can carry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckerResult {
    /// The witness proves the claim over a nonempty population.
    Verified,
    /// The certificate is sound and its population is empty.
    Inapplicable,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Artifact<'a> {
    pub role: &'a str,
    pub artifact_id: &'a str,
    pub digest: D,
    pub byte_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyBinding<'a> {
    pub policy_id: &'a str,
    pub policy_version: &'a str,
    pub digest: D,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisionBinding<'a> {
    pub revision_id: &'a str,
    pub source_tree: D,
    pub generation: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage<'a> {
    pub unit: CoverageUnit,
    pub covered: u64,
    pub total: u64,
    pub population: D,
    pub population_source: &'a str,
    /// Present exactly when the population is empty.
    pub inapplicable: Option<InapplicableReason>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct WireRow<'a> {
    pub id: &'a str,
    pub inequality: Inequality,
}

/// Rows over named columns, with the optional core and witness path.
#[derive(Debug, PartialEq, Eq)]
pub struct System<'a> {
    pub variables: V<&'a str>,
    pub rows: V<WireRow<'a>>,
    /// Empty when the certificate names no core.
    pub core: V<&'a str>,
    /// `(day, event)` pairs. Empty when the certificate has no timeline.
    pub timeline: V<(&'a str, &'a str)>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Binding<'a> {
    pub schema: ArtifactSchema,
    pub digest: D,
    pub byte_size: u64,
    pub proof_profile: &'a str,
    pub bound: V<(&'a str, D)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Evidence<'a> {
    Farkas(System<'a>, Dual),
    /// The tree is in postorder. A variable index is a column of the system.
    Split(System<'a>, V<Branch>),
    Join(Join<'a>),
    TooFull(TooFull<'a>),
    Ledger(Ledger<'a>),
    Binding(Binding<'a>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Certificate<'a> {
    pub version: Version,
    pub certificate_id: &'a str,
    pub claim: ClaimKind,
    pub inputs: V<Artifact<'a>>,
    pub output: Artifact<'a>,
    pub policy: PolicyBinding<'a>,
    pub revision: RevisionBinding<'a>,
    pub checker_version: &'a str,
    pub producer: &'a str,
    pub coverage: Coverage<'a>,
    pub evidence: Evidence<'a>,
}

/// Decode and replay certificate bytes.
///
/// `Verified` covers the witness inside the envelope. It gives no coverage
/// credit. [`crate::coverage::credit`] also loads the pinned files.
pub fn replay_certificate(bytes: &[u8], f: &mut Fuel) -> Result<CheckerResult, BudgetError> {
    let replayed = json::parse(bytes, f).and_then(|doc| Certificate::decode(&doc, f)?.replay(f));
    match replayed {
        Ok(result) => Ok(result),
        Err(Error::Budget(e)) => Err(e),
        Err(_) => Ok(CheckerResult::Rejected),
    }
}

impl<'a> Certificate<'a> {
    pub fn decode(doc: &'a JsonValue, f: &mut Fuel) -> R<Self> {
        Self::read(doc.root(), f)
    }
    pub(crate) fn read(root: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = [
            "schema",
            "schema_version",
            "certificate_id",
            "claim",
            "inputs",
            "output",
            "policy",
            "revision",
            "checker_version",
            "producer",
            "coverage",
            "evidence",
        ];
        let o = closed(root, &required, &[], f)?;
        o.tag("schema", "weavon.certificate")?;
        let mut inputs = V::new();
        for input in o.items("inputs")? {
            inputs.push(Artifact::read(input, f)?, f)?;
        }
        let policy = closed(
            o.at("policy")?,
            &["policy_id", "policy_version", "policy_digest_sha256"],
            &[],
            f,
        )?;
        let revision = closed(
            o.at("revision")?,
            &["revision_id", "source_tree_digest_sha256"],
            &["generation"],
            f,
        )?;
        Ok(Self {
            version: Version::read(o.at("schema_version")?)?,
            certificate_id: o.text("certificate_id")?,
            claim: ClaimKind::read(o.at("claim")?)?,
            inputs,
            output: Artifact::read(o.at("output")?, f)?,
            policy: PolicyBinding {
                policy_id: policy.text("policy_id")?,
                policy_version: policy.text("policy_version")?,
                digest: policy.digest("policy_digest_sha256")?,
            },
            revision: RevisionBinding {
                revision_id: revision.text("revision_id")?,
                source_tree: revision.digest("source_tree_digest_sha256")?,
                generation: match revision.find("generation") {
                    Some(node) => Some(count(node, f)?),
                    None => None,
                },
            },
            checker_version: o.text("checker_version")?,
            producer: o.text("producer")?,
            coverage: Coverage::read(o.at("coverage")?, f)?,
            evidence: Evidence::read(o.at("evidence")?, f)?,
        })
    }

    /// Replay the certificate, then write its canonical bytes.
    pub fn encode(&self, f: &mut Fuel) -> R<Buf> {
        self.replay(f)?;
        canonical(self, f)
    }

    /// Recompute the claim. An error means that the witness does not prove it.
    pub fn replay(&self, f: &mut Fuel) -> R<CheckerResult> {
        self.check_names(f)?;
        self.check_pairing()?;
        match &self.evidence {
            Evidence::Farkas(system, dual) => self.check_farkas(system, dual, f)?,
            Evidence::Split(system, tree) => self.check_split(system, tree, f)?,
            Evidence::Join(join) => join.check(f)?,
            Evidence::TooFull(bound) => bound.check(f)?,
            Evidence::Ledger(ledger) => ledger.check(&self.coverage, f)?,
            Evidence::Binding(binding) => self.check_binding(binding, f)?,
        }
        Ok(if self.coverage.total == 0 {
            CheckerResult::Inapplicable
        } else {
            CheckerResult::Verified
        })
    }

    fn check_names(&self, f: &mut Fuel) -> R<()> {
        let c = &self.coverage;
        require(
            certificate_id(self.certificate_id)
                && rule_id(self.policy.policy_id)
                && semver(self.policy.policy_version)
                && item_id(self.revision.revision_id)
                && semver(self.checker_version)
                && single_line(self.producer)
                && single_line(c.population_source)
                && !self.inputs.is_empty(),
        )?;
        let mut pins = self.inputs.iter().chain([&self.output]);
        require(pins.all(|x| item_id(x.role) && item_id(x.artifact_id)))?;
        unique(self.inputs.iter().map(|x| (x.role, x.artifact_id)), f)?;
        if c.covered > c.total || (c.total == 0) != c.inapplicable.is_some() {
            return Err(Error::Inventory);
        }
        Ok(())
    }

    /// Check which units and evidence can support the claim.
    fn check_pairing(&self) -> R<()> {
        use {ClaimKind as C, CoverageUnit as U};
        let unit = self.coverage.unit;
        let glyph = self.claim == C::GlyphMappingEvidence;
        let units: &[U] = match self.claim {
            C::NormImpossible | C::NormClash => &[U::Norm],
            C::NoNormClash => &[U::Norm, U::ContextClass],
            C::LayoutOptimum | C::LayoutTooFull => &[U::Page],
            C::FigureCover => &[U::Atom],
            C::InverseTypesetFeasible => &[U::Atom, U::Page],
            C::MergeConservesEdits => &[U::Edit],
            C::AllDependentsAccounted => &[U::Dependent],
            C::TexDualOutputAligned => &[U::Formula, U::Word],
            C::ContentPreserved => &[U::Atom, U::Word, U::Page],
            C::FaithfulRedaction => &[U::Word],
            C::SafeOutput => &[U::Byte, U::Rule],
            C::PdfProfileConformance => &[U::Rule],
            C::GlyphMappingEvidence => &[U::Glyph],
        };
        let concrete = self.coverage.total > 0;
        let supported = match (&self.evidence, self.claim) {
            (Evidence::Farkas(system, _), claim) | (Evidence::Split(system, _), claim) => {
                let path = !system.timeline.is_empty() && system.core.len() >= 2;
                concrete && (claim == C::NormImpossible || claim == C::NormClash && path)
            }
            (Evidence::Join(_), claim) => concrete && claim == C::LayoutOptimum,
            (Evidence::TooFull(_), claim) => concrete && claim == C::LayoutTooFull,
            (Evidence::Ledger(ledger), C::FigureCover) => {
                ledger.item_kind == crate::ledger::ItemKind::PageAtom
            }
            (Evidence::Binding(binding), claim) => match (claim, binding.schema) {
                (C::FaithfulRedaction, schema) => schema == ArtifactSchema::Disclosure,
                (C::SafeOutput, schema) => schema == ArtifactSchema::DisarmReport,
                (C::PdfProfileConformance, schema) => schema == ArtifactSchema::PdfProfile,
                (C::GlyphMappingEvidence, schema) => schema == ArtifactSchema::GlyphEvidence,
                (_, ArtifactSchema::GlyphEvidence) => false,
                (claim, _) => detached(claim),
            },
            (Evidence::Ledger(_), claim) => detached(claim),
        };
        if units.contains(&unit) && supported && (!glyph || self.version == Version::V1_1) {
            Ok(())
        } else {
            Err(Error::Evidence)
        }
    }

    fn check_farkas(&self, system: &System<'_>, dual: &Dual, f: &mut Fuel) -> R<()> {
        let (rows, core) = system.check(f)?;
        let used = farkas::replay(&rows, system.variables.len(), dual, f)?;
        if let Some(core) = core {
            if core != used {
                return Err(Error::Support);
            }
            farkas::minimal(&kept(&rows, &core, f)?, f)?;
        }
        Ok(())
    }

    fn check_split(&self, system: &System<'_>, tree: &[Branch], f: &mut Fuel) -> R<()> {
        let (rows, core) = system.check(f)?;
        let width = system.variables.len();
        let column = |var: Var| {
            let column = var.0 as usize;
            if column < width {
                Ok(column)
            } else {
                Err(Error::Unbound)
            }
        };
        let used = split::replay(&rows, width, tree, column, f)?;
        if let Some(core) = core {
            if core != used {
                return Err(Error::Support);
            }
            farkas::distinct(&kept(&rows, &core, f)?, f)?;
        }
        Ok(())
    }

    fn check_binding(&self, binding: &Binding<'_>, f: &mut Fuel) -> R<()> {
        require(binding.byte_size > 0 && rule_id(binding.proof_profile))?;
        unique(binding.bound.iter().map(|x| x.0), f)?;
        for &(label, digest) in binding.bound.iter() {
            f.step(self.inputs.len() + 1)?;
            require(item_id(label))?;
            // One role can name inputs and the output. Then the digest must match both.
            let output = label == self.output.role || label == "output";
            let mut pins = self.inputs.iter().filter(|x| x.role == label).peekable();
            let input = pins.peek().is_none() || pins.any(|x| x.digest == digest);
            if !input || output && digest != self.output.digest {
                return Err(Error::Mismatch);
            }
        }
        let bound = |label: &str| binding.bound.iter().any(|x| x.0 == label);
        if !bound(self.output.role) {
            return Err(Error::Evidence);
        }
        match self.claim {
            ClaimKind::FaithfulRedaction => {
                let public = |x: &Artifact<'_>| REDACTION_ROLES.contains(&x.role);
                let root = REDACTION_ROLES[0];
                if !self.inputs.iter().all(public)
                    || self.output.role != "disclosed_pdf"
                    || !self.inputs.iter().any(|x| x.role == root)
                    || !bound(root)
                {
                    return Err(Error::Evidence);
                }
                Ok(())
            }
            ClaimKind::GlyphMappingEvidence => crate::glyph::check_binding(self, binding),
            _ => Ok(()),
        }
    }
}

/// Claims that a ledger or a detached report can support.
fn detached(claim: ClaimKind) -> bool {
    use ClaimKind as C;
    matches!(
        claim,
        C::NoNormClash
            | C::InverseTypesetFeasible
            | C::MergeConservesEdits
            | C::AllDependentsAccounted
            | C::TexDualOutputAligned
            | C::ContentPreserved
    )
}

fn kept<'r>(rows: &[&'r Inequality], keep: &[bool], f: &mut Fuel) -> R<V<&'r Inequality>> {
    let mut out = V::new();
    for (row, &keep) in rows.iter().zip(keep) {
        if keep {
            out.push(*row, f)?;
        }
    }
    Ok(out)
}

/// Borrow each inequality and mark the rows of the named core.
type Rows<'r> = (V<&'r Inequality>, Option<V<bool>>);

impl System<'_> {
    fn check(&self, f: &mut Fuel) -> R<Rows<'_>> {
        require(!self.variables.is_empty() && !self.rows.is_empty())?;
        require(self.variables.iter().all(|name| variable(name)))?;
        unique(self.variables.iter(), f)?;
        let mut rows = V::new();
        for row in self.rows.iter() {
            require(row_id(row.id) && row.inequality.coeffs.len() == self.variables.len())?;
            f.step(row.inequality.coeffs.len())?;
            for &x in row.inequality.coeffs.iter().chain([&row.inequality.rhs]) {
                BigRational::from_wire(x, f)?;
            }
            rows.push(&row.inequality, f)?;
        }
        let ids = self.rows.iter().enumerate().map(|(i, row)| (row.id, i));
        let order = unique(ids, f)?;
        require(order.windows(2).all(|pair| pair[0].0 != pair[1].0))?;

        let mut latest = 0;
        for &(at, event) in self.timeline.iter() {
            f.step(1)?;
            let at = day(at)?;
            require(!event.is_empty())?;
            if at < latest {
                return Err(Error::Range);
            }
            latest = at;
        }
        if self.core.is_empty() {
            return Ok((rows, None));
        }
        let mut core = farkas::filled(rows.len(), false, f)?;
        for id in self.core.iter() {
            f.step(rounds(order.len()))?;
            let at = order.binary_search_by(|x| x.0.cmp(id));
            let row = order[at.map_err(|_| Error::Unbound)?].1;
            require(!core::mem::replace(&mut core[row], true))?;
        }
        Ok((rows, Some(core)))
    }

    fn read<'a>(o: Fields<'a>, rows_key: &str, f: &mut Fuel) -> R<System<'a>> {
        let mut variables = V::new();
        for name in o.items("variables")? {
            variables.push(json::text(name)?, f)?;
        }
        let mut rows = V::new();
        for row in o.items(rows_key)? {
            let o = closed(row, &["id", "coeffs", "rhs"], &["strict"], f)?;
            rows.push(
                WireRow {
                    id: o.text("id")?,
                    inequality: Inequality {
                        coeffs: fractions(o.at("coeffs")?, f)?,
                        rhs: fraction(o.at("rhs")?, f)?,
                        strict: optional_flag(o, "strict")?,
                    },
                },
                f,
            )?;
        }
        let mut core = V::new();
        if let Some(ids) = o.find("core_ids") {
            for id in nonempty(ids)? {
                core.push(json::text(id)?, f)?;
            }
        }
        let mut timeline = V::new();
        if let Some(steps) = o.find("witness_timeline") {
            for step in nonempty(steps)? {
                let o = closed(step, &["day", "event"], &[], f)?;
                timeline.push((o.text("day")?, o.text("event")?), f)?;
            }
        }
        Ok(System {
            variables,
            rows,
            core,
            timeline,
        })
    }
}

pub(crate) fn nonempty(node: JsonRef<'_>) -> R<json::Items<'_>> {
    let all = items(node)?;
    require(all.len() > 0)?;
    Ok(all)
}
pub(crate) fn optional_flag(o: Fields<'_>, key: &str) -> R<bool> {
    o.find(key).map_or(Ok(false), json::flag)
}
pub(crate) fn fractions(node: JsonRef<'_>, f: &mut Fuel) -> R<V<Fraction>> {
    let all = items(node)?;
    let mut out = V::new();
    out.try_reserve_exact(all.len(), f)?;
    for x in all {
        out.push(fraction(x, f)?, f)?;
    }
    Ok(out)
}

impl<'a> Artifact<'a> {
    fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = ["role", "artifact_id", "digest_sha256", "byte_size"];
        let o = closed(node, &required, &[], f)?;
        Ok(Self {
            role: o.text("role")?,
            artifact_id: o.text("artifact_id")?,
            digest: o.digest("digest_sha256")?,
            byte_size: o.count("byte_size", f)?,
        })
    }
}

impl<'a> Coverage<'a> {
    pub(crate) fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let required = [
            "applicability",
            "unit",
            "covered",
            "total",
            "population_digest",
            "population_source",
        ];
        let o = closed(node, &required, &["inapplicable_reason"], f)?;
        let inapplicable = match (o.text("applicability")?, o.find("inapplicable_reason")) {
            ("applicable", None) => None,
            ("inapplicable", Some(reason)) => Some(InapplicableReason::read(reason)?),
            _ => return Err(Error::Syntax),
        };
        Ok(Self {
            unit: CoverageUnit::read(o.at("unit")?)?,
            covered: o.count("covered", f)?,
            total: o.count("total", f)?,
            population: o.digest("population_digest")?,
            population_source: o.text("population_source")?,
            inapplicable,
        })
    }
}

impl Dual {
    pub(crate) fn read(o: Fields<'_>, f: &mut Fuel) -> R<Self> {
        Ok(Self {
            multipliers: fractions(o.at("multipliers")?, f)?,
            rhs: fraction(o.at("derived_rhs")?, f)?,
            strict: optional_flag(o, "derived_strict")?,
        })
    }
}

/// The deepest tree has 17 levels, so this recursion is bounded.
pub(crate) fn read_tree(
    node: JsonRef<'_>,
    depth: usize,
    var: &impl Fn(&str, &mut Fuel) -> R<Var>,
    tree: &mut V<Branch>,
    f: &mut Fuel,
) -> R<u32> {
    if depth > 16 {
        return Err(Error::Split);
    }
    let kind = node.get("branch_kind").ok_or(Error::Syntax)?;
    let branch = match json::text(kind)? {
        "farkas_leaf" => {
            let required = ["branch_kind", "multipliers", "derived_rhs"];
            Branch::Leaf(Dual::read(
                closed(node, &required, &["derived_strict"], f)?,
                f,
            )?)
        }
        "nested_split" => {
            let required = [
                "branch_kind",
                "split_variable",
                "split_bound",
                "left_branch",
                "right_branch",
            ];
            let o = closed(node, &required, &[], f)?;
            read_split(o, depth, var, tree, f)?
        }
        _ => return Err(Error::Syntax),
    };
    let at = u32::try_from(tree.len()).map_err(|_| Error::Range)?;
    tree.push(branch, f)?;
    Ok(at)
}

pub(crate) fn read_split(
    o: Fields<'_>,
    depth: usize,
    var: &impl Fn(&str, &mut Fuel) -> R<Var>,
    tree: &mut V<Branch>,
    f: &mut Fuel,
) -> R<Branch> {
    Ok(Branch::Split {
        var: var(o.text("split_variable")?, f)?,
        bound: decimal(o.text("split_bound")?, f)?,
        left: read_tree(o.at("left_branch")?, depth + 1, var, tree, f)?,
        right: read_tree(o.at("right_branch")?, depth + 1, var, tree, f)?,
    })
}

impl<'a> Evidence<'a> {
    fn read(node: JsonRef<'a>, f: &mut Fuel) -> R<Self> {
        let kind = node.get("kind").ok_or(Error::Syntax)?;
        match json::text(kind)? {
            "farkas_combination" => {
                let required = [
                    "kind",
                    "variables",
                    "constraints",
                    "multipliers",
                    "derived_rhs",
                ];
                let optional = ["derived_strict", "core_ids", "witness_timeline"];
                let o = closed(node, &required, &optional, f)?;
                Ok(Self::Farkas(
                    System::read(o, "constraints", f)?,
                    Dual::read(o, f)?,
                ))
            }
            "split_proof" => {
                let required = [
                    "kind",
                    "variables",
                    "base_constraints",
                    "split_variable",
                    "split_bound",
                    "left_branch",
                    "right_branch",
                ];
                let o = closed(node, &required, &["core_ids", "witness_timeline"], f)?;
                let system = System::read(o, "base_constraints", f)?;
                let variables = &system.variables;
                let var = |name: &str, f: &mut Fuel| {
                    f.step(variables.len())?;
                    let at = variables.iter().position(|x| *x == name);
                    Ok(Var(at.ok_or(Error::Unbound)? as u32))
                };
                let mut tree = V::new();
                let root = read_split(o, 0, &var, &mut tree, f)?;
                tree.push(root, f)?;
                Ok(Self::Split(system, tree))
            }
            "cost_table_replay" => match node.get("mode").map(json::text) {
                Some(Ok("two_table_join")) => Ok(Self::Join(Join::read(node, f)?)),
                Some(Ok("height_bound_infeasible")) => Ok(Self::TooFull(TooFull::read(node, f)?)),
                _ => Err(Error::Syntax),
            },
            "exact_cover_ledger" => Ok(Self::Ledger(Ledger::read(node, f)?)),
            "digest_binding" => {
                let required = [
                    "kind",
                    "artifact_schema",
                    "artifact_digest_sha256",
                    "artifact_bytes",
                    "proof_profile",
                    "bound_digests",
                ];
                let o = closed(node, &required, &[], f)?;
                let mut bound = V::new();
                for x in nonempty(o.at("bound_digests")?)? {
                    let o = closed(x, &["label", "digest_sha256"], &[], f)?;
                    bound.push((o.text("label")?, o.digest("digest_sha256")?), f)?;
                }
                Ok(Self::Binding(Binding {
                    schema: ArtifactSchema::read(o.at("artifact_schema")?)?,
                    digest: o.digest("artifact_digest_sha256")?,
                    byte_size: o.count("artifact_bytes", f)?,
                    proof_profile: o.text("proof_profile")?,
                    bound,
                }))
            }
            _ => Err(Error::Syntax),
        }
    }
}

impl Emit for Certificate<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("certificate_id", self.certificate_id)?;
            w.field("checker_version", self.checker_version)?;
            w.field("claim", &self.claim)?;
            w.field("coverage", &self.coverage)?;
            w.field("evidence", &self.evidence)?;
            w.field("inputs", &*self.inputs)?;
            w.field("output", &self.output)?;
            w.field("policy", &self.policy)?;
            w.field("producer", self.producer)?;
            w.field("revision", &self.revision)?;
            w.field("schema", "weavon.certificate")?;
            w.field("schema_version", &self.version)
        })
    }
}
impl Emit for PolicyBinding<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("policy_digest_sha256", &self.digest)?;
            w.field("policy_id", self.policy_id)?;
            w.field("policy_version", self.policy_version)
        })
    }
}
impl Emit for RevisionBinding<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.optional("generation", &self.generation)?;
            w.field("revision_id", self.revision_id)?;
            w.field("source_tree_digest_sha256", &self.source_tree)
        })
    }
}
impl Emit for Artifact<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("artifact_id", self.artifact_id)?;
            w.field("byte_size", &self.byte_size)?;
            w.field("digest_sha256", &self.digest)?;
            w.field("role", self.role)
        })
    }
}
impl Emit for Coverage<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            let applicability = match self.inapplicable {
                None => "applicable",
                Some(_) => "inapplicable",
            };
            w.field("applicability", applicability)?;
            w.field("covered", &self.covered)?;
            w.optional("inapplicable_reason", &self.inapplicable)?;
            w.field("population_digest", &self.population)?;
            w.field("population_source", self.population_source)?;
            w.field("total", &self.total)?;
            w.field("unit", &self.unit)
        })
    }
}
impl Emit for WireRow<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("coeffs", &*self.inequality.coeffs)?;
            w.field("id", self.id)?;
            w.field("rhs", &self.inequality.rhs)?;
            w.field("strict", &self.inequality.strict)
        })
    }
}
impl System<'_> {
    fn emit_path(&self, w: &mut Writer<'_>) -> R<()> {
        if self.timeline.is_empty() {
            return Ok(());
        }
        w.key("witness_timeline")?;
        w.array(|w| {
            self.timeline.iter().try_for_each(|(day, event)| {
                w.object(|w| {
                    w.field("day", *day)?;
                    w.field("event", *event)
                })
            })
        })
    }
}

/// Write the children and the split of one node. `name` resolves its variable.
pub(crate) fn emit_tree<'n>(
    tree: &[Branch],
    at: usize,
    name: &impl Fn(Var) -> R<&'n str>,
    w: &mut Writer<'_>,
) -> R<()> {
    w.object(|w| match tree.get(at).ok_or(Error::Split)? {
        Branch::Leaf(dual) => {
            w.field("branch_kind", "farkas_leaf")?;
            w.field("derived_rhs", &dual.rhs)?;
            w.field("derived_strict", &dual.strict)?;
            w.field("multipliers", &*dual.multipliers)
        }
        Branch::Split {
            var,
            bound,
            left,
            right,
        } => {
            w.field("branch_kind", "nested_split")?;
            w.key("left_branch")?;
            emit_tree(tree, *left as usize, name, w)?;
            w.key("right_branch")?;
            emit_tree(tree, *right as usize, name, w)?;
            w.field("split_bound", &Decimals(*bound))?;
            w.field("split_variable", name(*var)?)
        }
    })
}

impl Emit for Evidence<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        self.write(false, w)
    }
}
impl Evidence<'_> {
    /// Write the evidence, or the refutation of an RFC 10 finding.
    ///
    /// A finding names the same proofs differently and keeps its timeline
    /// outside the refutation.
    pub(crate) fn write(&self, finding: bool, w: &mut Writer<'_>) -> R<()> {
        let kind = |own, other| if finding { other } else { own };
        match self {
            Self::Farkas(system, dual) => w.object(|w| {
                w.field("constraints", &*system.rows)?;
                if !system.core.is_empty() {
                    w.field("core_ids", &*system.core)?;
                }
                w.field("derived_rhs", &dual.rhs)?;
                w.field("derived_strict", &dual.strict)?;
                w.field("kind", kind("farkas_combination", "farkas"))?;
                w.field("multipliers", &*dual.multipliers)?;
                w.field("variables", &*system.variables)?;
                if finding { Ok(()) } else { system.emit_path(w) }
            }),
            Self::Split(system, tree) => w.object(|w| {
                let Some(Branch::Split {
                    var,
                    bound,
                    left,
                    right,
                }) = tree.last()
                else {
                    return Err(Error::Split);
                };
                let name = |var: Var| {
                    let name = system.variables.get(var.0 as usize);
                    name.copied().ok_or(Error::Unbound)
                };
                w.field("base_constraints", &*system.rows)?;
                if !system.core.is_empty() {
                    w.field("core_ids", &*system.core)?;
                }
                w.field("kind", kind("split_proof", "split_farkas"))?;
                w.key("left_branch")?;
                emit_tree(tree, *left as usize, &name, w)?;
                w.key("right_branch")?;
                emit_tree(tree, *right as usize, &name, w)?;
                w.field("split_bound", &Decimals(*bound))?;
                w.field("split_variable", name(*var)?)?;
                w.field("variables", &*system.variables)?;
                if finding { Ok(()) } else { system.emit_path(w) }
            }),
            Self::Join(join) => join.emit(w),
            Self::TooFull(bound) => bound.emit(w),
            Self::Ledger(ledger) => ledger.emit(w),
            Self::Binding(binding) => w.object(|w| {
                w.field("artifact_bytes", &binding.byte_size)?;
                w.field("artifact_digest_sha256", &binding.digest)?;
                w.field("artifact_schema", &binding.schema)?;
                w.key("bound_digests")?;
                w.array(|w| {
                    binding.bound.iter().try_for_each(|(label, digest)| {
                        w.object(|w| {
                            w.field("digest_sha256", digest)?;
                            w.field("label", *label)
                        })
                    })
                })?;
                w.field("kind", "digest_binding")?;
                w.field("proof_profile", binding.proof_profile)
            }),
        }
    }
}
