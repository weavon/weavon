use super::executed::{Fact, Inventory};
use crate::{Digest32, Error, Fuel, Result, Sha256, charge};
use weavon_base::{BoundedBuf, BoundedVec};
use weavon_proof_check::{
    self as proof, coverage,
    ledger::{Disposition, Entry, ItemKind, Ledger},
    wire::{
        self, Artifact, Certificate, CheckerResult, ClaimKind, Coverage, CoverageUnit, Evidence,
        InapplicableReason, PolicyBinding, RevisionBinding, Version,
    },
};

/// The rules that a certificate of this crate states. The certificate names the
/// digest of these bytes.
pub const POLICY: &[u8] = b"tex.alignment/2\n\
every executed word and formula is in the HTML once and on the page at least once\n\
a copy is complete and a repeat, a hyphen, a header, a footer or an artifact earns no credit\n\
the MathML and the speech of a formula match the executed tree on one or more of its atoms\n\
each token has one role in the HTML and in the page report\n\
a space in a line of HTML text matches a gap in the PDF\n\
each figure has a pinned image and an authorized alternative\n\
each coordinate equals the tap after rounding to 1/65536 with ties away from zero\n\
the PDF with the tap on equals the PDF with the tap off\n";
const PROFILE: &str = "replay.tex_dual_output_aligned";
const POLICY_ID: &str = "tex.alignment";
const REVISION_ID: &str = "pinned-job";

/// One file that a certificate names, under the role and the ID that it uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceFile {
    pub role: &'static str,
    pub id: &'static str,
    pub bytes: Vec<u8>,
}

pub(super) struct Files<'a> {
    pub execution: &'a [u8],
    pub sources: &'a [u8],
    pub diff: &'a [u8],
    pub output: &'a [u8],
}

pub(super) fn evidence<'a>(
    files: &Files<'_>,
    populations: impl IntoIterator<Item = (CoverageUnit, &'a Vec<u8>)>,
    f: &mut Fuel,
) -> Result<Vec<EvidenceFile>> {
    let mut list = Vec::new();
    let fixed = [
        ("execution", "job", files.execution),
        ("page_diff", "tap", files.diff),
        ("result", "pair", files.output),
        ("policy", POLICY_ID, POLICY),
        ("source_tree", REVISION_ID, files.sources),
    ];
    let populations = populations
        .into_iter()
        .map(|(unit, bytes)| ("population", unit.name(), &bytes[..]));
    for (role, id, bytes) in fixed.into_iter().chain(populations) {
        charge(f, bytes.len(), 1)?;
        list.push(EvidenceFile {
            role,
            id,
            bytes: bytes.to_vec(),
        });
    }
    Ok(list)
}

struct Resolver<'a> {
    files: Vec<EvidenceFile>,
    request: Digest32,
    observed: &'a [u8],
}

fn copy(bytes: &[u8], f: &mut Fuel) -> proof::R<BoundedBuf> {
    f.step(bytes.len())?;
    let mut out = BoundedBuf::new();
    out.extend_from_slice(bytes, f)?;
    Ok(out)
}

impl proof::Pins for Resolver<'_> {
    fn load(
        &mut self,
        role: &str,
        id: &str,
        digest: Digest32,
        f: &mut Fuel,
    ) -> proof::R<BoundedBuf> {
        f.step(512)?;
        let bytes = self
            .files
            .iter()
            .find(|file| (file.role, file.id) == (role, id))
            .map(|file| &file.bytes[..])
            .ok_or(proof::Error::Evidence)?;
        f.step(bytes.len())?;
        if Sha256::digest(bytes) != digest {
            return Err(proof::Error::Mismatch);
        }
        copy(bytes, f)
    }
    fn observe(&mut self, profile: &str, request: Digest32, f: &mut Fuel) -> proof::R<BoundedBuf> {
        if profile != PROFILE || request != self.request {
            return Err(proof::Error::Evidence);
        }
        copy(self.observed, f)
    }
}

fn artifact<'a>(role: &'a str, id: &'a str, bytes: &[u8], f: &mut Fuel) -> Result<Artifact<'a>> {
    f.step(bytes.len())?;
    Ok(Artifact {
        role,
        artifact_id: id,
        digest: Sha256::digest(bytes),
        byte_size: bytes.len() as u64,
    })
}

/// Issues the certificate for one unit and replays it from the published files.
pub(super) fn certify(
    files: &Files<'_>,
    inv: &Inventory<'_>,
    passes: u32,
    unit: CoverageUnit,
    observed: &[u64],
    f: &mut Fuel,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let label = unit.name();
    charge(f, inv.order.len(), 1024)?;
    charge(f, 1, 4096)?;
    let mut names = Vec::new();
    let mut population = String::from("[");
    for id in &inv.order {
        f.step(64)?;
        if matches!(
            (unit, inv.tokens[id].fact),
            (CoverageUnit::Word, Fact::Word(_)) | (CoverageUnit::Formula, Fact::Formula(_))
        ) {
            if population.len() > 1 {
                population.push(',')
            }
            let item = format!("{label}-{id}");
            population.push_str(&format!("\"{item}\""));
            names.push((item, format!("t{id}")));
        }
    }
    population.push(']');
    let mut measured = String::from("[");
    charge(f, observed.len(), 512)?;
    for &id in observed {
        if measured.len() > 1 {
            measured.push(',');
        }
        measured.push_str(&format!(
            r#"{{"disposition":"covered","item_id":"{label}-{id}","owner_or_reason":"t{id}"}}"#
        ));
    }
    measured.push(']');
    let mut entries = BoundedVec::new();
    for (item_id, owner_or_reason) in &names {
        entries.push(
            Entry {
                item_id,
                disposition: Disposition::Covered,
                owner_or_reason,
            },
            f,
        )?;
    }
    let total = entries.len() as u64;
    let mut inputs = BoundedVec::new();
    inputs.push(artifact("execution", "job", files.execution, f)?, f)?;
    let diff = artifact("page_diff", "tap", files.diff, f)?;
    inputs.push(diff, f)?;
    let output = artifact("result", "pair", files.output, f)?;
    let mut identity = Sha256::new();
    identity.update(label.as_bytes());
    identity.update(Sha256::digest(files.execution).as_bytes());
    identity.update(output.digest.as_bytes());
    let id = format!("cert_{:.32}", format!("{:x}", identity.finalize()));
    f.step(measured.len())?;
    f.step(population.len())?;
    let certificate = Certificate {
        version: Version::V1_0,
        certificate_id: &id,
        claim: ClaimKind::TexDualOutputAligned,
        inputs,
        output,
        policy: PolicyBinding {
            policy_id: POLICY_ID,
            policy_version: "2.0.0",
            digest: Sha256::digest(POLICY),
        },
        revision: RevisionBinding {
            revision_id: REVISION_ID,
            source_tree: Sha256::digest(files.sources),
            generation: Some(u64::from(passes)),
        },
        checker_version: "1.0.0",
        producer: "weavon-tex-semantic/0.4.0",
        coverage: Coverage {
            unit,
            covered: total,
            total,
            population: Sha256::digest(population.as_bytes()),
            population_source: label,
            inapplicable: (total == 0).then_some(InapplicableReason::EmptyPopulation),
        },
        evidence: Evidence::Ledger(Ledger {
            digest: Sha256::digest(measured.as_bytes()),
            page_diff: Some(diff.digest),
            item_kind: ItemKind::TexMeaningToken,
            total,
            explained: total,
            residual: 0,
            complete: true,
            entries,
        }),
    };
    let bytes = certificate.encode(f)?;
    let expected = if total == 0 {
        CheckerResult::Inapplicable
    } else {
        CheckerResult::Verified
    };
    if wire::replay_certificate(&bytes, f)? != expected {
        return Err(Error::Proof);
    }
    let request = coverage::request(&bytes, f)?;
    f.step(request.len())?;
    let population = population.into_bytes();
    let mut pins = Resolver {
        files: evidence(files, [(unit, &population)], f)?,
        request: Sha256::digest(&request),
        observed: measured.as_bytes(),
    };
    if coverage::credit(&bytes, &mut pins, f)? != expected {
        return Err(Error::Proof);
    }
    Ok((bytes.into_vec(), population))
}
