use super::{
    Blob, Catalog, Drawing, Error, Match, Observation, Occurrence, PROFILE, Report, Result, Row,
    optics::{self, windows},
    sha,
};
use std::{collections::BTreeSet, rc::Rc};
use weavon_base::{Fuel, hash::Sha256};
use weavon_proof_check::{self as proof, Buf, D, Pins, V, coverage, glyph, wire::*};

fn tree(source: D) -> String {
    format!(r#"{{"source_pdf":"{source}"}}"#)
}

pub(super) fn encode(
    source: Blob,
    catalog: &Catalog<'_>,
    inventory: Blob,
    evidence: Blob,
    counts: (u64, u64),
    f: &mut Fuel,
) -> Result<String> {
    let policy = Blob::of(catalog.policy.as_bytes());
    let references = Blob::of(catalog.manifest.as_bytes());
    let mut inputs = V::new();
    let mut bound = V::new();
    for (role, file) in [
        ("source_pdf", source),
        ("text_show_inventory", inventory),
        ("references", references),
        ("normalization", policy),
    ] {
        inputs.push(
            Artifact {
                role,
                artifact_id: role,
                digest: file.digest,
                byte_size: file.len,
            },
            f,
        )?;
        bound.push((role, file.digest), f)?;
    }
    let output = Artifact {
        role: "glyph_evidence",
        artifact_id: "glyph_evidence",
        digest: evidence.digest,
        byte_size: evidence.len,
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
            digest: policy.digest,
        },
        revision: RevisionBinding {
            revision_id: "pdf",
            source_tree: sha(&tree(source.digest)),
            generation: None,
        },
        checker_version: "0.4.0",
        producer: "weavon-proof-service",
        coverage: glyph::coverage(inventory.digest, counts),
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
    inventory: &'a [u8],
    evidence: &'a [u8],
    request: D,
}

impl Pins for Host<'_> {
    fn load(&mut self, role: &str, id: &str, _digest: D, f: &mut Fuel) -> proof::R<Buf> {
        let data = match (role, id) {
            ("source_pdf", "source_pdf") => self.source,
            ("text_show_inventory", "text_show_inventory") => self.inventory,
            ("references", "references") => self.catalog.manifest.as_bytes(),
            ("normalization", "normalization") | ("policy", "pdf.glyph_policy_v1") => {
                self.catalog.policy.as_bytes()
            }
            ("source_tree", "pdf") => self.tree.as_bytes(),
            ("glyph_evidence", "glyph_evidence") | ("weavon.glyph_evidence", PROFILE) => {
                self.evidence
            }
            ("glyph_outline", v) => {
                let shown = v
                    .strip_prefix('g')
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| self.observed.shown.get(i))
                    .ok_or(proof::Error::Evidence)?;
                match self.observed.kinds[*shown as usize].drawing {
                    Drawing::Outline(glyph) => self.observed.outlines[glyph as usize].1.as_bytes(),
                    Drawing::Unavailable(_) => return Err(proof::Error::Evidence),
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
        for (i, o) in self.observed.occurrences().enumerate() {
            if i > 0 {
                bytes.push(b',', f)?
            }
            let s = match o.drawing {
                Drawing::Outline(glyph) => {
                    let key = self.observed.outlines[glyph as usize].0;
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

struct Question<'a> {
    source: &'a [u8],
    observed: &'a Observation,
    catalog: &'a Catalog<'a>,
    rows: &'a [Row],
    covered: u64,
}

impl Question<'_> {
    fn files(&self, f: &mut Fuel) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut inventory = Vec::new();
        self.observed.inventory(&mut inventory)?;
        let mut evidence = Vec::new();
        optics::evidence(
            &mut evidence,
            Sha256::digest(self.source),
            Sha256::digest(&inventory),
            self.observed,
            self.catalog,
            self.rows,
        )?;
        f.reserve(inventory.capacity() + evidence.capacity())?;
        Ok((inventory, evidence))
    }

    fn counts(&self) -> (u64, u64) {
        (self.covered, self.observed.shown.len() as u64)
    }

    /// Draw every outline again and check the complete certificate. Return it.
    fn credit(&self, f: &mut Fuel) -> Result<String> {
        let (inventory, evidence) = self.files(f)?;
        let source = Blob::of(self.source);
        let files = (Blob::of(&inventory), Blob::of(&evidence));
        let certificate = encode(source, self.catalog, files.0, files.1, self.counts(), f)?;
        let request = Sha256::digest(&coverage::request(certificate.as_bytes(), f)?);
        let mut host = Host {
            source: self.source,
            tree: tree(source.digest),
            observed: self.observed,
            catalog: self.catalog,
            inventory: &inventory,
            evidence: &evidence,
            request,
        };
        match coverage::credit(certificate.as_bytes(), &mut host, f)? {
            CheckerResult::Verified | CheckerResult::Inapplicable => Ok(certificate),
            CheckerResult::Rejected => Err(Error::Invalid),
        }
    }

    /// Check the decisions that follow from distances which are already verified.
    fn tally(&self, f: &mut Fuel) -> Result<()> {
        let (inventory, evidence) = self.files(f)?;
        let counts = glyph::tally(&evidence, self.catalog.files(&inventory), f)?;
        crate::wire::check(counts == self.counts())
    }
}

pub(super) fn check_literal(source: &[u8], report: &Report<'_>, f: &mut Fuel) -> Result<()> {
    let question = Question {
        source,
        observed: &report.observed,
        catalog: &report.catalog,
        rows: &report.rows,
        covered: report.covered,
    };
    crate::wire::check(question.credit(f)? == report.certificate)
}

/// The most drawings and references of one window.
///
/// The evidence of about 100 drawings and 48 references has 5000 distances, and the
/// parser of the checker fits its nodes into one megabyte. Each window builds its
/// drawings and references again, so a large document gets larger windows instead of
/// many more of them. Above 1200 drawings only wide windows fit the largest grant.
fn sizes(count: usize) -> (usize, usize) {
    match count {
        0..=1200 => (count.div_ceil(5).max(96), 48),
        _ => (512, 125),
    }
}
const SHOWS: usize = 1024;
const DISTANCES: usize = 4096;

/// Check the certificate of a large document in windows.
///
/// A distance depends only on two pinned outlines, a decision only on a row and a
/// claimed text, and an unmeasured show only on its reason. So one representative of
/// each is enough. Each window pins the digest of the source instead of its bytes.
pub(super) fn check_parts(
    report: &Report<'_>,
    verified: &std::collections::BTreeMap<D, Row>,
    f: &mut Fuel,
) -> Result<()> {
    let Report {
        catalog,
        observed,
        rows,
        matches,
        ..
    } = report;
    let source = report.source.digest.to_string();
    let source = source.as_bytes();

    let pending = observed.outlines.iter().zip(rows);
    let pending = Vec::from_iter(pending.filter(|((key, _), _)| !verified.contains_key(key)));
    let width = catalog.rows.len();
    let (drawings, references) = sizes(pending.len());
    for drawings in pending.chunks(windows(pending.len(), drawings)) {
        let blank = |glyph| Occurrence {
            code: 0,
            width: 1,
            text: Rc::from(""),
            leader: false,
            starts_page: false,
            vertical: false,
            replaced: false,
            drawing: Drawing::Outline(glyph),
        };
        let count = drawings.len() as u32;
        let window = Observation {
            kinds: (0..count).map(blank).collect(),
            shown: (0..count).collect(),
            outlines: drawings.iter().map(|x| x.0.clone()).collect(),
        };
        let step = windows(width, references);
        for start in (0..width).step_by(step) {
            let range = start..(start + step).min(width);
            let part = Catalog::of(catalog.rows[range.clone()].to_vec(), catalog.policy, f)?;
            let question = Question {
                source,
                observed: &window,
                catalog: &part,
                rows: &Vec::from_iter(drawings.iter().map(|x| Rc::from(&x.1[range.clone()]))),
                covered: 0,
            };
            question.credit(f)?;
        }
    }

    let undrawn = |o: &&Occurrence| matches!(o.drawing, Drawing::Unavailable(_));
    let undrawn = Vec::from_iter(observed.kinds.iter().filter(undrawn).cloned());
    let one = Catalog::of(catalog.rows[..1].to_vec(), catalog.policy, f)?;
    for kinds in undrawn.chunks(SHOWS) {
        let window = Observation {
            kinds: kinds.to_vec(),
            shown: (0..kinds.len() as u32).collect(),
            outlines: Vec::new(),
        };
        let question = Question {
            source,
            observed: &window,
            catalog: &one,
            rows: &[],
            covered: 0,
        };
        question.credit(f)?;
    }

    // Opposite errors cannot cancel, because no window mixes the two groups.
    for decisive in [true, false] {
        let mut pairs = BTreeSet::new();
        for (o, found) in observed.kinds.iter().zip(matches) {
            if let Drawing::Outline(glyph) = o.drawing
                && (*found != Match::Abstain) == decisive
            {
                pairs.insert((glyph, &o.text));
            }
        }
        let pairs = Vec::from_iter(pairs);
        for pairs in pairs.chunks((DISTANCES / width).max(1)) {
            let mut glyphs = Vec::from_iter(pairs.iter().map(|x| x.0 as usize));
            glyphs.dedup();
            let place = |glyph: u32| glyphs.partition_point(|&x| x < glyph as usize) as u32;
            let kind = |&(glyph, text): &(u32, &Rc<str>)| Occurrence {
                code: 0,
                width: 1,
                text: text.clone(),
                leader: false,
                starts_page: false,
                vertical: false,
                replaced: false,
                drawing: Drawing::Outline(place(glyph)),
            };
            let window = Observation {
                kinds: pairs.iter().map(kind).collect(),
                shown: (0..pairs.len() as u32).collect(),
                outlines: glyphs
                    .iter()
                    .map(|&i| observed.outlines[i].clone())
                    .collect(),
            };
            let question = Question {
                source,
                observed: &window,
                catalog,
                rows: &Vec::from_iter(glyphs.iter().map(|&i| rows[i].clone())),
                covered: if decisive { pairs.len() as u64 } else { 0 },
            };
            question.tally(f)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const LEFT: &str = "[[[0,0],[0,100],[40,100],[40,0]]]";
    const RIGHT: &str = "[[[0,0],[0,50],[90,50],[90,0]]]";
    const POLICY: &str = r#"{"support":{"distance":50,"margin":5},"discrepancy":{"distance":5,"rival":15,"margin":5,"next":5,"family":175}}"#;

    fn fuel() -> Fuel {
        Fuel::new(1 << 30, 1 << 40, 64)
    }

    /// Check a document of 1100 shows after `change` has altered its reading.
    fn checked(change: impl FnOnce(&mut Report<'_>)) -> Result<()> {
        let row = |id, text, outline| super::super::Reference {
            id,
            text,
            class: text,
            family: "f",
            outline,
        };
        let f = &mut fuel();
        let rows = vec![row("a", "I", LEFT), row("b", "l", RIGHT)];
        let catalog = Catalog::of(rows, POLICY, f)?;
        let show = |text: &str, drawing| Occurrence {
            code: 0,
            width: 1,
            text: text.into(),
            leader: false,
            starts_page: false,
            vertical: false,
            replaced: false,
            drawing,
        };
        let observed = Observation {
            kinds: vec![
                show("I", Drawing::Outline(0)),
                show("x", Drawing::Unavailable("type3_font")),
            ],
            shown: (0..1100).map(|i| i % 2).collect(),
            outlines: vec![(sha(LEFT), LEFT.into())],
        };
        let rows = optics::measure(&observed, &catalog, &BTreeMap::new(), f)?;
        let mut report = Report::new(Blob::of(b"%PDF-"), observed, catalog, rows, f)?;
        change(&mut report);
        check_parts(&report, &BTreeMap::new(), f)
    }

    #[test]
    fn windows_check_every_part_of_a_large_document() {
        assert_eq!(checked(|_| {}), Ok(()));
        let reason = |report: &mut Report<'_>| {
            report.observed.kinds.remove(0);
            report.observed.outlines.clear();
            report.rows.clear();
            report.matches.remove(0);
            report.observed.shown.fill(0);
        };
        assert_eq!(checked(reason), Ok(()));
        let unknown = |report: &mut Report<'_>| {
            reason(report);
            report.observed.kinds[0].drawing = Drawing::Unavailable("lost");
        };
        assert_eq!(checked(unknown), Err(Error::Invalid));
        let closer = |report: &mut Report<'_>| report.rows[0] = Rc::from([[0; 4]; 2]);
        assert_eq!(checked(closer), Err(Error::Invalid));
        let undecided = |report: &mut Report<'_>| report.matches[0] = Match::Abstain;
        assert_eq!(checked(undecided), Err(Error::Invalid));
    }
}
