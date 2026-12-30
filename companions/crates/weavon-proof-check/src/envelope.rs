//! The certificates of the RFC 11, 12 and 14 reports.

use crate::{
    Buf, Error, R, V,
    coverage::{Blob, Pins, Tally},
    disarm,
    json::{self, Each, Emit, Writer, canonical, each, hash},
    living, recovered,
    request::Request,
    wire::{
        Artifact, ArtifactSchema, Binding, Certificate, ClaimKind, Evidence, PolicyBinding,
        RevisionBinding, Version,
    },
};
use weavon_base::{Fuel, json::JsonRef};

pub(crate) const CHECKER: &str = "1.0.0";

/// Which report a body belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// An RFC 14 report with `task = refigure`.
    FigureCover,
    /// An RFC 11 living graph.
    AllDependentsAccounted,
}

impl Profile {
    /// The fields that repeat a fact of the sources, in byte order.
    fn facts(self) -> &'static [&'static str] {
        match self {
            Self::FigureCover => &recovered::FACTS,
            Self::AllDependentsAccounted => &living::FACTS,
        }
    }
}

/// Replay a report body and write the only certificate that it supports.
pub fn envelope(profile: Profile, body: &[u8], f: &mut Fuel) -> R<Buf> {
    seal(profile, json::parse(body, f)?.root(), f)
}

fn seal(profile: Profile, root: JsonRef<'_>, f: &mut Fuel) -> R<Buf> {
    match profile {
        Profile::FigureCover => recovered::envelope(root, f),
        Profile::AllDependentsAccounted => living::envelope(root, f),
    }
}

/// Replay a complete report, compare its certificate and read its source again.
pub fn verify(profile: Profile, report: &[u8], pins: &mut dyn Pins, f: &mut Fuel) -> R<()> {
    let doc = json::parse(report, f)?;
    let root = doc.root();
    let expected = seal(profile, root, f)?;
    let certificate = root.get("certificate").ok_or(Error::Evidence)?;
    let received = canonical(&certificate, f)?;
    f.step(received.len())?;
    if *received != *expected {
        return Err(Error::Mismatch);
    }
    let certificate = Certificate::read(certificate, f)?;
    fresh(
        &Request::of(&certificate, f)?,
        root,
        profile.facts(),
        pins,
        f,
    )
}

/// Replay a pinned report body, require it to support this certificate and read
/// its source again.
pub(crate) fn replay_report(
    certificate: &Certificate<'_>,
    schema: ArtifactSchema,
    body: &[u8],
    pins: &mut dyn Pins,
    f: &mut Fuel,
) -> R<()> {
    let doc = json::parse(body, f)?;
    let root = doc.root();
    let profile = match schema {
        ArtifactSchema::DisarmReport => None,
        ArtifactSchema::LivingGraph => Some(Profile::AllDependentsAccounted),
        ArtifactSchema::Recovered => Some(Profile::FigureCover),
        _ => return Err(Error::Evidence),
    };
    let mut sealed = V::new();
    match profile {
        Some(profile) => sealed.push(seal(profile, root, f)?, f)?,
        None => sealed = disarm::seal(root, f)?,
    }
    let received = canonical(certificate, f)?;
    f.step(received.len())?;
    if !sealed.iter().any(|x| **x == *received) {
        return Err(Error::Mismatch);
    }
    match profile {
        Some(profile) => fresh(
            &Request::of(certificate, f)?,
            root,
            profile.facts(),
            pins,
            f,
        ),
        None => disarm::observe(root, pins, f),
    }
}

/// Require the answer of the host to equal the named fields of a report.
pub(crate) fn fresh(
    request: &Request<'_>,
    root: JsonRef<'_>,
    facts: &[&str],
    pins: &mut dyn Pins,
    f: &mut Fuel,
) -> R<()> {
    let claimed = canonical(&Subset(root, facts), f)?;
    let observed = request.observe(pins, f)?;
    f.step(observed.len())?;
    if *observed == *claimed {
        Ok(())
    } else {
        Err(Error::Mismatch)
    }
}

/// The named fields of an object. The names are in byte order.
struct Subset<'a>(JsonRef<'a>, &'a [&'a str]);

impl Emit for Subset<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            let mut names = self.1.iter();
            names.try_for_each(|name| w.field(name, &self.0.get(name).ok_or(Error::Syntax)?))
        })
    }
}

/// What one RFC 11 or RFC 12 report binds.
pub(crate) struct Envelope<'a> {
    pub(crate) claim: ClaimKind,
    pub(crate) schema: ArtifactSchema,
    pub(crate) producer: &'a str,
    pub(crate) policy: &'a str,
    pub(crate) revision_id: &'a str,
    pub(crate) generation: u64,
    pub(crate) source: Blob,
    pub(crate) result: Blob,
    pub(crate) report: Blob,
    pub(crate) inventory: Tally<'a>,
}

impl Envelope<'_> {
    pub(crate) fn encode(&self, f: &mut Fuel) -> R<Buf> {
        let claim = self.claim.name();
        let id = CertificateName::new(&(claim, self.report.digest), f)?;
        let profile = replay_profile(claim, f)?;
        let mut inputs = V::new();
        inputs.push(self.source.artifact("source", self.revision_id), f)?;
        let mut bound = V::new();
        bound.push(("source", self.source.digest), f)?;
        bound.push(("result", self.result.digest), f)?;
        let certificate = Certificate {
            version: Version::V1_0,
            certificate_id: id.text()?,
            claim: self.claim,
            inputs,
            output: self.result.artifact("result", claim),
            policy: PolicyBinding::named(self.policy, f)?,
            revision: RevisionBinding {
                revision_id: self.revision_id,
                source_tree: self.source.digest,
                generation: Some(self.generation),
            },
            checker_version: CHECKER,
            producer: self.producer,
            coverage: self.inventory.coverage(),
            evidence: Evidence::Binding(Binding {
                schema: self.schema,
                digest: self.report.digest,
                byte_size: self.report.size,
                proof_profile: utf8(&profile)?,
                bound,
            }),
        };
        certificate.encode(f)
    }
}

/// `replay.` and the name of the claim.
pub(crate) fn replay_profile(claim: &str, f: &mut Fuel) -> R<Buf> {
    let mut name = Buf::new();
    name.extend_from_slice(b"replay.", f)?;
    name.extend_from_slice(claim.as_bytes(), f)?;
    Ok(name)
}
pub(crate) fn utf8(bytes: &[u8]) -> R<&str> {
    core::str::from_utf8(bytes).map_err(|_| Error::Syntax)
}

impl<'a> PolicyBinding<'a> {
    /// A policy whose name is its complete content.
    pub(crate) fn named(policy_id: &'a str, f: &mut Fuel) -> R<Self> {
        Ok(Self {
            policy_id,
            policy_version: CHECKER,
            digest: hash(policy_id, f)?,
        })
    }
}

impl Blob {
    pub(crate) fn artifact<'a>(self, role: &'a str, artifact_id: &'a str) -> Artifact<'a> {
        Artifact {
            role,
            artifact_id,
            digest: self.digest,
            byte_size: self.size,
        }
    }
}

/// `cert_` or `fnd_` and the first 32 hexadecimal digits of a canonical hash.
pub(crate) struct CertificateName(Buf);

impl CertificateName {
    pub(crate) fn new<T: Emit + ?Sized>(x: &T, f: &mut Fuel) -> R<Self> {
        Self::with("cert_", x, f)
    }
    pub(crate) fn with<T: Emit + ?Sized>(prefix: &str, x: &T, f: &mut Fuel) -> R<Self> {
        let digest = canonical(&hash(x, f)?, f)?;
        let mut name = Buf::new();
        name.extend_from_slice(prefix.as_bytes(), f)?;
        name.extend_from_slice(&digest[1..33], f)?;
        Ok(Self(name))
    }
    pub(crate) fn text(&self) -> R<&str> {
        utf8(&self.0)
    }
}

/// An array of canonical values in their given order.
pub(crate) fn listed<T>(all: impl Fn() -> T) -> Each<impl Fn(&mut Writer<'_>) -> R<()>>
where
    T: Iterator<Item: Emit>,
{
    each(move |w| all().try_for_each(|x| w.item(&x)))
}
