use super::{Bundle, Catalog, Drawing, Error, Observation, PROFILE, Result, sha};
use weavon_base::{Fuel, hash::Sha256};
use weavon_proof_check::{self as proof, Buf, D, Pins, V, coverage, glyph, wire::*};

fn tree(source: D) -> String {
    format!(r#"{{"source_pdf":"{source}"}}"#)
}

pub(super) fn encode(
    source: &[u8],
    catalog: &Catalog<'_>,
    inventory: &str,
    evidence: &str,
    counts: (u64, u64),
    f: &mut Fuel,
) -> Result<String> {
    f.step(source.len() + inventory.len() + catalog.manifest.len() + evidence.len())?;
    let mut inputs = V::new();
    let mut bound = V::new();
    let source_hash = Sha256::digest(source);
    for (role, bytes, digest) in [
        ("source_pdf", source, source_hash),
        ("text_show_inventory", inventory.as_bytes(), sha(inventory)),
        (
            "references",
            catalog.manifest.as_bytes(),
            sha(&catalog.manifest),
        ),
        (
            "normalization",
            catalog.policy.as_bytes(),
            sha(catalog.policy),
        ),
    ] {
        inputs.push(
            Artifact {
                role,
                artifact_id: role,
                digest,
                byte_size: bytes.len() as u64,
            },
            f,
        )?;
        bound.push((role, digest), f)?;
    }
    let output = Artifact {
        role: "glyph_evidence",
        artifact_id: "glyph_evidence",
        digest: sha(evidence),
        byte_size: evidence.len() as u64,
    };
    bound.push((output.role, output.digest), f)?;
    let binding = Binding {
        schema: ArtifactSchema::GlyphEvidence,
        digest: output.digest,
        byte_size: output.byte_size,
        proof_profile: PROFILE,
        bound,
    };
    let id = format!("cert_{}", &output.digest.to_string()[..32]);
    let cert = Certificate {
        version: Version::V1_1,
        certificate_id: &id,
        claim: ClaimKind::GlyphMappingEvidence,
        inputs,
        output,
        policy: PolicyBinding {
            policy_id: "pdf.glyph_policy_v1",
            policy_version: "1.0.0",
            digest: sha(catalog.policy),
        },
        revision: RevisionBinding {
            revision_id: "pdf",
            source_tree: sha(&tree(source_hash)),
            generation: None,
        },
        checker_version: "0.4.0",
        producer: "weavon-proof-service",
        coverage: glyph::coverage(sha(inventory), counts),
        evidence: Evidence::Binding(binding),
    };
    cert.replay(f)?;
    String::from_utf8(cert.encode(f)?.into_vec()).map_err(|_| Error::Invalid)
}

struct Host<'a> {
    source: &'a [u8],
    tree: String,
    observed: &'a Observation,
    catalog: &'a Catalog<'a>,
    bundle: &'a Bundle,
    request: D,
}

impl Pins for Host<'_> {
    fn load(&mut self, role: &str, id: &str, _digest: D, f: &mut Fuel) -> proof::R<Buf> {
        let files = &self.bundle;
        let data = match (role, id) {
            ("source_pdf", "source_pdf") => self.source,
            ("text_show_inventory", "text_show_inventory") => files.inventory.as_bytes(),
            ("references", "references") => self.catalog.manifest.as_bytes(),
            ("normalization", "normalization") | ("policy", "pdf.glyph_policy_v1") => {
                self.catalog.policy.as_bytes()
            }
            ("source_tree", "pdf") => self.tree.as_bytes(),
            ("glyph_evidence", "glyph_evidence") | ("weavon.glyph_evidence", PROFILE) => {
                files.evidence.as_bytes()
            }
            ("glyph_outline", v) => {
                let index = v
                    .strip_prefix('g')
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or(proof::Error::Evidence)?;
                let o = self
                    .observed
                    .shown
                    .get(index)
                    .ok_or(proof::Error::Evidence)?;
                match &o.drawing {
                    Drawing::Outline(_, s) => s.as_bytes(),
                    _ => return Err(proof::Error::Evidence),
                }
            }
            ("reference_outline", v) => {
                let rows = &self.catalog.rows;
                let i = rows
                    .binary_search_by_key(&v, |r| r.id)
                    .map_err(|_| proof::Error::Evidence)?;
                rows[i].outline.as_bytes()
            }
            _ => return Err(proof::Error::Evidence),
        };
        let mut bytes = Buf::new();
        bytes.extend_from_slice(data, f)?;
        Ok(bytes)
    }

    fn observe(&mut self, profile: &str, request: D, f: &mut Fuel) -> proof::R<Buf> {
        if profile != PROFILE || request != self.request {
            return Err(proof::Error::Evidence);
        }
        let mut bytes = Buf::new();
        bytes.push(b'[', f)?;
        for (i, o) in self.observed.shown.iter().enumerate() {
            if i > 0 {
                bytes.push(b',', f)?
            }
            let s = match &o.drawing {
                Drawing::Outline(key, _) => {
                    format!(r#"{{"occurrence_id":"g{i}","outline_sha256":"{key}"}}"#)
                }
                Drawing::Unavailable(reason) => {
                    format!(r#"{{"occurrence_id":"g{i}","unavailable":"{reason}"}}"#)
                }
            };
            bytes.extend_from_slice(s.as_bytes(), f)?;
        }
        bytes.push(b']', f)?;
        Ok(bytes)
    }
}

pub(super) fn credit(
    source: &[u8],
    catalog: &Catalog<'_>,
    observed: &Observation,
    bundle: &Bundle,
    f: &mut Fuel,
) -> Result<()> {
    let cert = bundle.certificate.as_bytes();
    let request = Sha256::digest(&coverage::request(cert, f)?);
    let mut host = Host {
        source,
        tree: tree(Sha256::digest(source)),
        observed,
        catalog,
        bundle,
        request,
    };
    match coverage::credit(cert, &mut host, f)? {
        CheckerResult::Verified | CheckerResult::Inapplicable => Ok(()),
        CheckerResult::Rejected => Err(Error::Invalid),
    }
}

/// The distance to a reference depends only on two pinned outlines. The decision
/// depends on the row and the claimed text. Check one representative of every
/// such pair. Checking the decisive and abstaining groups separately prevents
/// opposite classification errors from cancelling in a total.
pub(super) fn check_rows(
    source: &[u8],
    catalog: &Catalog<'_>,
    observed: &Observation,
    rows: &crate::optics::Rows,
    verified: &crate::optics::Rows,
    decisions: &crate::optics::Decisions,
    f: &mut Fuel,
) -> Result<()> {
    let width = catalog.rows.len();
    let mut drawn = std::collections::BTreeSet::new();
    for decisive in [true, false] {
        let group = decisions
            .iter()
            .filter(|(_, (_, m))| (*m != crate::optics::Match::Abstain) == decisive);
        let mut pending = Vec::new();
        let mut cached = Vec::new();
        for ((key, _), (i, _)) in group {
            if verified.contains_key(key) || !drawn.insert(*key) {
                cached.push(*i);
            } else {
                pending.push(*i);
            }
        }
        for (indices, redraw) in [(&pending, true), (&cached, false)] {
            let cells = if redraw { 12288 } else { 4096 };
            for chunk in indices.chunks((cells / width).max(1)) {
                let mut window = Observation::default();
                for &i in chunk {
                    let o = &observed.shown[i];
                    let Drawing::Outline(key, outline) = &o.drawing else {
                        return Err(Error::Invalid);
                    };
                    window.outlines.insert(*key, outline.clone());
                    window.shown.push(o.clone());
                }
                let inventory = window.inventory(f)?;
                let evidence =
                    crate::optics::evidence(source, &window, &inventory, catalog, rows, f)?;
                let n = chunk.len() as u64;
                let counts = (if decisive { n } else { 0 }, n);
                if redraw {
                    let certificate = encode(source, catalog, &inventory, &evidence, counts, f)?;
                    let bundle = Bundle {
                        certificate,
                        evidence,
                        inventory,
                        findings: String::new(),
                    };
                    credit(source, catalog, &window, &bundle, f)?;
                } else {
                    crate::wire::check(
                        glyph::tally(evidence.as_bytes(), catalog.files(&inventory), f)? == counts,
                    )?;
                }
            }
        }
    }
    Ok(())
}
