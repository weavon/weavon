//! The question that a host answers from its own reading of the sources.

use crate::{
    Buf, D, Error, R, V,
    coverage::Pins,
    envelope::{CHECKER, replay_profile, utf8},
    json::{Emit, Writer, hash},
    wire::{
        Artifact, ArtifactSchema, Certificate, ClaimKind, CoverageUnit, Evidence, PolicyBinding,
        RevisionBinding,
    },
};
use weavon_base::Fuel;

/// The shape of the answer. One claim can have more than one shape.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    /// The complete entry array of a ledger.
    Ledger,
    /// The facts that a report repeats from its sources.
    Report,
    /// A table of layout candidates.
    Join,
    /// The least height of each variant.
    HeightBound,
    /// The outline that each occurrence draws.
    Glyph,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Ledger => "ledger",
            Self::Report => "report",
            Self::Join => "join",
            Self::HeightBound => "height_bound",
            Self::Glyph => "glyph",
        }
    }
}

/// One population, by the unit that it counts.
pub(crate) type Population<'a> = (CoverageUnit, &'a str, D);

/// Everything that an answer depends on, without the answer that the producer claims.
pub(crate) struct Request<'a> {
    pub(crate) operation: Operation,
    pub(crate) profile: Buf,
    /// Absent when one answer serves more than one claim.
    pub(crate) claim: Option<ClaimKind>,
    pub(crate) policy: PolicyBinding<'a>,
    pub(crate) revision: RevisionBinding<'a>,
    pub(crate) inputs: V<Artifact<'a>>,
    /// Absent when nothing was released, or when the output is the claimed answer.
    pub(crate) output: Option<Artifact<'a>>,
    pub(crate) population: Option<Population<'a>>,
}

impl<'a> Request<'a> {
    /// The question behind one certificate.
    pub(crate) fn of(x: &Certificate<'a>, f: &mut Fuel) -> R<Self> {
        use ArtifactSchema as S;
        let operation = match (&x.evidence, x.claim) {
            // The line break trials of a decompiled document need its layout engine.
            (Evidence::Ledger(_), ClaimKind::InverseTypesetFeasible) => None,
            (Evidence::Ledger(_), ClaimKind::FigureCover) => Some(Operation::Report),
            (Evidence::Ledger(_), _) => Some(Operation::Ledger),
            (Evidence::Join(_), _) => Some(Operation::Join),
            (Evidence::TooFull(_), _) => Some(Operation::HeightBound),
            (Evidence::Binding(x), _) => match x.schema {
                S::LivingGraph => Some(Operation::Report),
                S::GlyphEvidence => Some(Operation::Glyph),
                _ => None,
            },
            (Evidence::Farkas(..) | Evidence::Split(..), _) => None,
        };
        let operation = operation.ok_or(Error::Evidence)?;
        let mut profile = Buf::new();
        match operation {
            Operation::Ledger | Operation::Report => profile = replay_profile(x.claim.name(), f)?,
            Operation::Join | Operation::HeightBound => {
                profile.extend_from_slice(b"replay.cost_table", f)?;
            }
            Operation::Glyph => profile.extend_from_slice(crate::glyph::PROFILE.as_bytes(), f)?,
        }
        let mut inputs = V::new();
        for pin in x.inputs.iter() {
            // RFC 14 pins the claimed report body among its inputs.
            if operation != Operation::Report || pin.role != "report" {
                inputs.push(*pin, f)?;
            }
        }
        let c = &x.coverage;
        Ok(Self {
            operation,
            profile,
            claim: Some(x.claim),
            policy: x.policy,
            revision: x.revision,
            inputs,
            output: (operation != Operation::Glyph).then_some(x.output),
            population: Some((c.unit, c.population_source, c.population)),
        })
    }

    /// Ask the host. The caller compares the answer with the claimed one.
    pub(crate) fn observe(&self, pins: &mut dyn Pins, f: &mut Fuel) -> R<Buf> {
        let digest = hash(self, f)?;
        pins.observe(utf8(&self.profile)?, digest, f)
    }
}

impl Emit for Request<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.optional("claim", &self.claim)?;
            w.field("inputs", &*self.inputs)?;
            w.field("operation", self.operation.name())?;
            w.optional("output", &self.output)?;
            w.field("policy", &self.policy)?;
            if let Some((unit, source, digest)) = &self.population {
                w.key("population")?;
                w.object(|w| {
                    w.field("digest_sha256", digest)?;
                    w.field("source", *source)?;
                    w.field("unit", unit)
                })?;
            }
            w.field("profile", utf8(&self.profile)?)?;
            w.field("profile_version", CHECKER)?;
            w.field("revision", &self.revision)?;
            w.field("schema", "weavon.replay_request")?;
            w.field("schema_version", "1.0")
        })
    }
}
