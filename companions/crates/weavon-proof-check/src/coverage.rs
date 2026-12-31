//! Credit for a certificate whose pinned files were loaded and counted again.

use crate::{
    Buf, D, Error, R, V,
    arithmetic::Fraction,
    envelope::replay_report,
    glyph,
    grammar::unique,
    json::{self, Emit, Writer, canonical, items, sha256},
    ledger::{self, Entry, Ledger},
    request::Request,
    wire::{Artifact, ArtifactSchema, Certificate, CheckerResult, ClaimKind, Coverage, Evidence},
};
use weavon_base::{
    Fuel,
    json::{JsonKind, JsonRef},
};

/// Bytes that the host resolves without the producer.
///
/// Neither method returns a verdict. This crate hashes and compares each result.
pub trait Pins {
    /// Return the file that this role and identifier name, if it has this digest.
    ///
    /// Return [`Error::Evidence`] for a missing file and for an unknown name. The
    /// names are claims of the producer, and only the host can know them.
    fn load(&mut self, role: &str, id: &str, digest: D, f: &mut Fuel) -> R<Buf>;
    /// Read the sources again and return the canonical answer to one request.
    ///
    /// `request` is the SHA-256 of a manifest that [`request`] or
    /// [`crate::disarm::request`] writes. The manifest names every pinned file, the
    /// output, the policy, the revision and the population, but not the claimed
    /// answer. Answer only a request whose files were all read. Return
    /// [`Error::Evidence`] for each other one.
    fn observe(&mut self, profile: &str, request: D, f: &mut Fuel) -> R<Buf>;
}

/// The manifest of the question behind a certificate. The host answers it.
///
/// A clash has no question, because its case holds every fact. The disarm claims
/// share the question of their report, see [`crate::disarm::request`]. Both give
/// [`Error::Evidence`] here, as does a claim that no replay supports.
pub fn request(certificate: &[u8], f: &mut Fuel) -> R<Buf> {
    let doc = json::parse(certificate, f)?;
    let certificate = Certificate::decode(&doc, f)?;
    json::canonical(&Request::of(&certificate, f)?, f)
}

/// Load one file and check its digest and its size.
pub(crate) fn load(
    pins: &mut dyn Pins,
    (role, id): (&str, &str),
    digest: D,
    size: Option<u64>,
    f: &mut Fuel,
) -> R<Buf> {
    let bytes = pins.load(role, id, digest, f)?;
    if sha256(&bytes, f)? != digest || size.is_some_and(|size| size != bytes.len() as u64) {
        return Err(Error::Mismatch);
    }
    Ok(bytes)
}

/// The exact covered share. An empty population has no share.
pub fn share(coverage: &Coverage<'_>, f: &mut Fuel) -> R<Option<Fraction>> {
    use crate::arithmetic::BigRational;
    if coverage.covered > coverage.total {
        return Err(Error::Inventory);
    }
    if coverage.total == 0 {
        return Ok(None);
    }
    let total = BigRational::integer(coverage.total.into(), f)?;
    let covered = BigRational::integer(coverage.covered.into(), f)?;
    covered.div(&total, f)?.to_wire(f).map(Some)
}

/// Replay a certificate, load each file that it pins and count its population.
///
/// A ledger claim needs one entry for each item of the population, and the same
/// entries as the host's answer to its [`request`]. A report claim needs the
/// replay of the complete report. Clash and layout claims need their case, so use
/// [`crate::norm::replay`] or [`crate::cost::verify_layout`].
pub fn credit(bytes: &[u8], pins: &mut dyn Pins, f: &mut Fuel) -> R<CheckerResult> {
    let doc = json::parse(bytes, f)?;
    let certificate = Certificate::decode(&doc, f)?;
    let result = certificate.replay(f)?;
    load_pins(&certificate, pins, f)?;
    match (&certificate.evidence, certificate.claim) {
        (Evidence::Ledger(_), ClaimKind::FigureCover) => {
            let schema = ArtifactSchema::Recovered;
            let report = |x: &&Artifact<'_>| x.role == "report" && x.artifact_id == schema.name();
            let report = certificate
                .inputs
                .iter()
                .find(report)
                .ok_or(Error::Evidence)?;
            let id = (report.role, report.artifact_id);
            let body = load(pins, id, report.digest, Some(report.byte_size), f)?;
            replay_report(&certificate, schema, &body, pins, f)?;
        }
        (Evidence::Ledger(ledger), _) => count_ledger(&certificate, ledger, pins, f)?,
        (Evidence::Binding(binding), claim) => {
            let id = (binding.schema.name(), binding.proof_profile);
            let artifact = load(pins, id, binding.digest, Some(binding.byte_size), f)?;
            if claim == ClaimKind::GlyphMappingEvidence {
                glyph::replay(&certificate, &artifact, pins, f)?;
            } else {
                replay_report(&certificate, binding.schema, &artifact, pins, f)?;
            }
        }
        _ => return Err(Error::Evidence),
    }
    Ok(result)
}

/// Load each file that the envelope pins outside its evidence and its coverage.
pub(crate) fn load_pins(x: &Certificate<'_>, pins: &mut dyn Pins, f: &mut Fuel) -> R<()> {
    for x in x.inputs.iter().chain([&x.output]) {
        let id = (x.role, x.artifact_id);
        load(pins, id, x.digest, Some(x.byte_size), f)?;
    }
    load(
        pins,
        ("policy", x.policy.policy_id),
        x.policy.digest,
        None,
        f,
    )?;
    let id = ("source_tree", x.revision.revision_id);
    load(pins, id, x.revision.source_tree, None, f).map(|_| ())
}

/// Load the independent inventory of a coverage block and count its items.
pub(crate) fn count_population(x: &Coverage<'_>, pins: &mut dyn Pins, f: &mut Fuel) -> R<u64> {
    let id = ("population", x.population_source);
    let inventory = load(pins, id, x.population, None, f)?;
    let inventory = json::parse(&inventory, f)?;
    Ok(population(inventory.root(), f)?.len() as u64)
}

/// The identifiers of an independent population, in its own order.
pub(crate) fn population<'a>(node: JsonRef<'a>, f: &mut Fuel) -> R<V<Item<'a>>> {
    let mut ids = V::new();
    for x in items(node)? {
        let id = match x.kind() {
            JsonKind::String(id) => Item::Id(id),
            JsonKind::Object(_) => Item::Atom(
                json::count(x.get("page").ok_or(Error::Inventory)?, f)?,
                json::text(x.get("atom_id").ok_or(Error::Inventory)?)?,
            ),
            _ => return Err(Error::Inventory),
        };
        ids.push(id, f)?;
    }
    unique(ids.iter().copied(), f)?;
    Ok(ids)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Item<'a> {
    Id(&'a str),
    /// A page and the atom on it. The ledger names it `p{page}/{atom_id}`.
    Atom(u64, &'a str),
}

impl Item<'_> {
    pub(crate) fn names(self, id: &str) -> bool {
        match self {
            Self::Id(x) => x == id,
            Self::Atom(page, atom) => id
                .strip_prefix('p')
                .and_then(|id| id.split_once('/'))
                .is_some_and(|(p, a)| {
                    a == atom && !p.starts_with(['0', '+']) && p.parse() == Ok(page)
                }),
        }
    }
}

fn count_ledger(
    certificate: &Certificate<'_>,
    ledger: &Ledger<'_>,
    pins: &mut dyn Pins,
    f: &mut Fuel,
) -> R<()> {
    let request = Request::of(certificate, f)?;
    let coverage = &certificate.coverage;
    let id = ("population", coverage.population_source);
    let inventory = load(pins, id, coverage.population, None, f)?;
    let inventory = json::parse(&inventory, f)?;
    let ids = population(inventory.root(), f)?;
    let measured = request.observe(pins, f)?;
    if sha256(&measured, f)? != ledger.digest {
        return Err(Error::Mismatch);
    }
    let measured = json::parse(&measured, f)?;
    let full = ledger::entries(measured.root(), f)?;
    f.step(full.len())?;
    let mut rest = full.iter();
    // The inline entries keep the order of the complete ledger.
    let inline = ledger.entries.iter().all(|x| rest.any(|y| x == y));
    if !inline || ledger.complete && ledger.entries.len() != full.len() {
        return Err(Error::Mismatch);
    }
    cover(coverage, &ids, &full, f)
}

/// Require one entry for each item in the same order, and the claimed counts.
fn cover(coverage: &Coverage<'_>, ids: &[Item<'_>], entries: &[Entry<'_>], f: &mut Fuel) -> R<()> {
    let (covered, residual) = ledger::tally(entries, f)?;
    f.step(ids.len())?;
    if (coverage.covered, coverage.total) != (covered, covered + residual)
        || ids.len() != entries.len()
        || !ids.iter().zip(entries).all(|(id, x)| id.names(x.item_id))
    {
        return Err(Error::Inventory);
    }
    Ok(())
}

/// Coverage as the RFC 11, 12 and 14 reports write it.
#[derive(Clone, Copy)]
pub(crate) struct Tally<'a> {
    pub(crate) unit: crate::wire::CoverageUnit,
    pub(crate) source: &'a str,
    pub(crate) population: D,
    pub(crate) covered: u64,
    pub(crate) total: u64,
}

impl<'a> Tally<'a> {
    pub(crate) fn coverage(self) -> Coverage<'a> {
        Coverage {
            unit: self.unit,
            covered: self.covered,
            total: self.total,
            population: self.population,
            population_source: self.source,
            inapplicable: (self.total == 0)
                .then_some(crate::wire::InapplicableReason::EmptyPopulation),
        }
    }
    /// Require the reported coverage to equal the count.
    pub(crate) fn matches(self, node: JsonRef<'_>, f: &mut Fuel) -> R<()> {
        if Coverage::read(node, f)? == self.coverage() {
            Ok(())
        } else {
            Err(Error::Inventory)
        }
    }
}

/// `{digest_sha256, byte_size}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Blob {
    pub(crate) digest: D,
    pub(crate) size: u64,
}

impl Blob {
    /// A nonempty file.
    pub(crate) fn read(node: JsonRef<'_>, f: &mut Fuel) -> R<Self> {
        let o = json::closed(node, &["digest_sha256", "byte_size"], &[], f)?;
        let size = o.count("byte_size", f)?;
        if size == 0 {
            return Err(Error::Range);
        }
        Ok(Self {
            digest: o.digest("digest_sha256")?,
            size,
        })
    }
    /// The digest and size of canonical bytes.
    pub(crate) fn of<T: Emit + ?Sized>(x: &T, f: &mut Fuel) -> R<Self> {
        let bytes = canonical(x, f)?;
        Ok(Self {
            digest: sha256(&bytes, f)?,
            size: bytes.len() as u64,
        })
    }
}
impl Emit for Blob {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            w.field("byte_size", &self.size)?;
            w.field("digest_sha256", &self.digest)
        })
    }
}
