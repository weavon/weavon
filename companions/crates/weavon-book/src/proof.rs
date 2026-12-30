use crate::{
    Error, Result,
    frame::{self, Frame},
    publication::Model,
    source,
};
use alloc::{format, string::String, vec::Vec};
use weavon_base::{
    BoundedBuf, Fuel,
    hash::{Digest32, Sha256},
};
use weavon_flow::{
    CertificatePinRole, ChooserKind, Freshness, GroundedCertificate, LayoutDocument, LayoutProfile,
    TimingTelemetry,
    wire::{OwnedOptimumCertificateInput, build_owned_optimum_certificate},
};
use weavon_proof_check::{
    self as proof,
    cost::{LayoutPin, verify_layout},
    coverage::request,
    wire::{CheckerResult, replay_certificate},
};

pub const SOURCE: &str = "source.json";
pub const HISTORY: &str = "history.json";
pub const LAYOUT: &str = "layout.json";
pub const FRAME: &str = "frame.bin";
pub const CERTIFICATE: &str = "certificate.json";
pub(crate) const NAMES: [&str; 5] = [CERTIFICATE, FRAME, HISTORY, LAYOUT, SOURCE];
const VERSION: &str = "0.4.0";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    V1,
    V2,
}

impl Encoding {
    pub fn stored(frame: &[u8]) -> Result<Self> {
        match frame.get(..4) {
            Some(b"WBK\x01") => Ok(Self::V1),
            Some(b"WBK\x02") => Ok(Self::V2),
            _ => Err(Error::Invalid),
        }
    }

    pub fn policy(self) -> &'static str {
        match self {
            Self::V1 => "book.frame_v1",
            Self::V2 => "book.frame_v2",
        }
    }
}

pub(crate) fn identity(generation: u64, ticket: u64) -> String {
    format!("book.{generation}.{ticket}")
}

/// The inverse of [`identity`]. Only the exact form it writes is accepted.
fn read_identity(revision: &str) -> Result<(u64, u64)> {
    let mut parts = revision.splitn(3, '.').skip(1);
    let mut next = || parts.next()?.parse().ok();
    let id = next().zip(next()).ok_or(Error::Invalid)?;
    if identity(id.0, id.1) != revision {
        return Err(Error::Invalid);
    }
    Ok(id)
}

pub(crate) fn read_layout(bytes: &[u8], f: &mut Fuel) -> Result<LayoutDocument> {
    Ok(LayoutDocument::from_json_verified(
        core::str::from_utf8(bytes).map_err(|_| Error::Invalid)?,
        f,
    )?)
}

/// What a revision adds to the model it publishes.
#[derive(Clone, Copy)]
pub(crate) struct Stamp {
    pub generation: u64,
    pub ticket: u64,
    pub timing: TimingTelemetry,
    pub encoding: Encoding,
}

pub(crate) struct Publication {
    pub layout: String,
    pub proof: GroundedCertificate,
    pub offsets: Vec<usize>,
    pub document: LayoutDocument,
}

/// Replace the reported pages with the measured frame of every page.
pub(crate) fn expand(doc: &mut LayoutDocument, model: &Model, f: &mut Fuel) -> Result<()> {
    let book = &model.book;
    let pages = &book.committed_solution().pages;
    doc.pages.clear();
    weavon_base::try_reserve_exact(&mut doc.pages, pages.len(), f)?;
    f.step(pages.len())?;
    for page in pages {
        doc.pages.push(frame::page_frame(book.config(), page)?);
    }
    doc.verify_semantics()?;
    Ok(())
}

/// Check one revision from its own bytes.
///
/// The source is decoded and solved cold. The layout, the certificate and the frame must then
/// equal what that solve publishes, and the certificate must replay against the source and the
/// frame. No session and no store is read, so a revision of any generation can be checked. The
/// layout can be the stored one or the one that `BookSession::full_layout` returns.
pub fn verify_revision(
    layout: &[u8],
    certificate: &[u8],
    source: &[u8],
    frame: &[u8],
    f: &mut Fuel,
) -> Result<()> {
    let doc = read_layout(layout, f)?;
    let (generation, ticket) = read_identity(&doc.revision_id)?;
    let stamp = Stamp {
        generation,
        ticket,
        timing: doc.timing,
        encoding: Encoding::stored(frame)?,
    };
    let model = Model::solve(source::input(source, f)?, f)?;
    let mut p = Publication::build(&model, stamp, f)?;
    if doc.pages.len() != p.document.pages.len() {
        expand(&mut p.document, &model, f)?;
        p.layout = p.document.to_json(f)?;
    }
    p.verify(layout, certificate, source, frame, f)
}

impl Publication {
    pub fn build(model: &Model, stamp: Stamp, f: &mut Fuel) -> Result<Self> {
        let Stamp {
            generation,
            ticket,
            timing,
            encoding,
        } = stamp;
        let book = &model.book;
        if book.freshness() != Freshness::Exact {
            return Err(Error::Invalid);
        }
        let frame = Frame::paint(book, generation, encoding, f)?;
        let source = source::source(book, model.radius, encoding, None, f)?;
        let revision = identity(generation, ticket);
        let page_count = frame.pages.len() as u64;
        let chosen = frame.join.rows.first().ok_or(Error::Invalid)?;
        let suffix_cut = *chosen.breaks.last().ok_or(Error::Invalid)?;
        f.reserve(size_of_val(chosen.breaks.as_slice()) + 512)?;
        let proof = build_owned_optimum_certificate(
            OwnedOptimumCertificateInput {
                cert_id: &format!("cert_{generation:016x}{ticket:016x}"),
                policy_id: encoding.policy(),
                policy_version: "1.0.0",
                revision_id: &revision,
                generation,
                source_bytes: source,
                frame_bytes: frame.bytes,
                page_count,
                prefix_cut: frame.join.cut,
                suffix_cut,
                chosen: chosen.clone(),
                candidates: frame.join.rows,
                least_outside_window: frame.join.least_outside,
            },
            f,
        )?;
        let mut doc = LayoutDocument {
            layout_id: format!("lay_{generation:016x}{ticket:016x}"),
            producer: "weavon-book".into(),
            engine_version: VERSION.into(),
            policy_id: Some(encoding.policy().into()),
            profile: LayoutProfile::BookIncremental,
            chooser_kind: ChooserKind::Optimize,
            freshness: Freshness::Exact,
            revision_id: revision,
            generation,
            source_digest_sha256: proof.source_digest_sha256,
            frame_digest_sha256: proof.frame_digest_sha256,
            timing,
            page_count,
            pages: frame.pages,
            book_state: Some(frame.state),
            word_replay_config: None,
            fit_contract: None,
            optimum_certificate_digest_sha256: Some(proof.certificate_digest_sha256),
        };
        if encoding == Encoding::V2 && page_count > 2 {
            doc.verify_semantics()?;
            doc.pages.retain(|p| p.page == 1 || p.page == page_count);
        }
        Ok(Self {
            layout: doc.to_json(f)?,
            proof,
            offsets: frame.offsets,
            document: doc,
        })
    }

    /// Check a certificate alone and against the layout that pins it.
    pub fn replay(doc: &LayoutDocument, certificate: &[u8], f: &mut Fuel) -> Result<()> {
        doc.verify_paired_certificate(certificate, CertificatePinRole::Optimum, f)?;
        if replay_certificate(certificate, f)? != CheckerResult::Verified {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    pub fn verify(
        &self,
        layout: &[u8],
        certificate: &[u8],
        source: &[u8],
        frame: &[u8],
        f: &mut Fuel,
    ) -> Result<()> {
        let same_layout = layout == self.layout.as_bytes();
        let decoded;
        let doc = if same_layout {
            &self.document
        } else {
            decoded = read_layout(layout, f)?;
            &decoded
        };
        Self::replay(doc, certificate, f)?;
        let expected = Sha256::digest(&request(self.proof.certificate_json.as_bytes(), f)?);
        let mut host = Host {
            proof: &self.proof,
            revision: &self.document.revision_id,
            expected,
            source,
            frame,
        };
        verify_layout(layout, certificate, LayoutPin::Optimum, &mut host, f)?;
        if !same_layout
            || certificate != self.proof.certificate_json.as_bytes()
            || source != self.proof.source_bytes
            || frame != self.proof.frame_bytes
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

struct Host<'a> {
    proof: &'a GroundedCertificate,
    revision: &'a str,
    expected: Digest32,
    source: &'a [u8],
    frame: &'a [u8],
}

impl proof::Pins for Host<'_> {
    fn load(
        &mut self,
        role: &str,
        id: &str,
        _digest: Digest32,
        f: &mut Fuel,
    ) -> proof::R<BoundedBuf> {
        let p = self.proof;
        let bytes = match role {
            "source_document" if id == p.source_artifact_id => self.source,
            "source_tree" if id == self.revision => self.source,
            "layout_frame" if id == p.frame_artifact_id => self.frame,
            "policy" if id == p.policy_id => &p.policy_bytes,
            "population" if id == p.population_source => &p.population_bytes,
            _ => return Err(proof::Error::Evidence),
        };
        let mut out = BoundedBuf::new();
        out.extend_from_slice(bytes, f)?;
        Ok(out)
    }
    fn observe(&mut self, profile: &str, digest: Digest32, f: &mut Fuel) -> proof::R<BoundedBuf> {
        if profile != "replay.cost_table" || digest != self.expected {
            return Err(proof::Error::Evidence);
        }
        let mut out = BoundedBuf::new();
        out.extend_from_slice(&self.proof.table_bytes, f)?;
        Ok(out)
    }
}
