use crate::gather::Gather as _;
use std::io::Write;

use super::xml::decode;
use super::xmp::Xmp;
use crate::doc::CosDoc;
use crate::error::{CosResult, Result, skip_damage};
use crate::incremental::IncrementalWriter;
use crate::limits::CosLimits;
use crate::object::{Dict, ObjRef};
use crate::overlay::Overlay;
use crate::redact::{names_in_packet, plain_packet};
use crate::syntax::is_one_of;

pub(super) const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
pub(super) const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";

/// The standards that the XMP metadata of a PDF claims. The part of a claim is
/// empty when the metadata names the standard, but a reader cannot find one
/// part. [`StandardClaims::invalid`] has such a claim.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StandardClaims {
    /// The PDF/A claim.
    pub pdfa: Option<PdfAClaim>,
    /// The part of PDF/UA, for example `1`.
    pub pdfua: Option<String>,
}

/// A PDF/A claim.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfAClaim {
    /// The part of PDF/A, for example `2`. It is empty for a claim with no one
    /// part, as [`StandardClaims`] describes.
    pub part: String,
    /// The conformance level, for example `U`. It is empty when the packet
    /// has none.
    pub conformance: String,
}

impl PdfAClaim {
    /// Returns `true` when a file that satisfies `self` satisfies `other`.
    fn covers(&self, other: &PdfAClaim) -> bool {
        let rank = |level: &str| ["B", "U", "A"].iter().position(|&known| known == level);
        let (own, needed) = (rank(&self.conformance), rank(&other.conformance));
        self.part == other.part
            && (self.conformance == other.conformance || (needed.is_some() && own > needed))
    }

    /// Returns an XMP packet with this claim and no other property. Returns
    /// `None` when the part is not 1, 2 or 3, or when the level is not `A`,
    /// `B` or `U`.
    pub fn packet(&self) -> Option<String> {
        let PdfAClaim { part, conformance } = self;
        if !is_one_of(part.as_bytes(), "1 2 3") || !is_one_of(conformance.as_bytes(), "A B U") {
            return None;
        }
        Some(new_packet(&say!(
            "<pdfaid:part>{}</pdfaid:part>\
             <pdfaid:conformance>{}</pdfaid:conformance>",
            part,
            conformance
        )))
    }
}

fn new_packet(claim: &str) -> String {
    let binding = match claim {
        "" => String::new(),
        _ => say!(" xmlns:pdfaid=\"{}\"", PDFA_ID),
    };
    say!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\"{}>{}\
         </rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>",
        binding,
        claim
    )
}

impl StandardClaims {
    pub(crate) fn packet_or_empty(&self) -> String {
        let claim = self.pdfa.as_ref().and_then(PdfAClaim::packet);
        claim.unwrap_or_else(|| new_packet(""))
    }

    /// Reads the claims of `doc`.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::get_object`], and a limit or a stop of the
    /// read.
    pub fn of(doc: &CosDoc<'_>) -> CosResult<Self> {
        let overlay = Overlay::new(doc);
        let metadata = overlay.stream(doc.catalog()?.get(b"Metadata"))?;
        let Some((_, packet)) = metadata else {
            return Ok(StandardClaims::default());
        };
        match skip_damage(overlay.decode(&packet))? {
            Some(data) => Ok(StandardClaims::in_packet(&data, doc.limits())?),
            None => Ok(StandardClaims {
                pdfa: Some(PdfAClaim::default()),
                pdfua: Some(String::new()),
            }),
        }
    }

    fn in_packet(data: &[u8], limits: &CosLimits) -> Result<Self> {
        let xmp = decode(data).and_then(|text| Xmp::read(&text, limits));
        let xmp = skip_damage(xmp)?;
        let part = |namespace| match &xmp {
            Some(xmp) => xmp.claimed_part(namespace),
            None => names_in_packet(data, namespace).then(String::new),
        };
        let conformance = xmp.as_ref().and_then(|xmp| xmp.get(PDFA_ID, "conformance"));
        Ok(StandardClaims {
            pdfa: part(PDFA_ID).map(|part| PdfAClaim {
                part,
                conformance: conformance.unwrap_or_default().to_owned(),
            }),
            pdfua: part(PDFUA_ID),
        })
    }

    /// Returns each claim whose part is not a part of the standard.
    pub fn invalid(&self) -> StandardClaims {
        let is_invalid = |part: &str, parts| !is_one_of(part.as_bytes(), parts);
        StandardClaims {
            pdfa: (self.pdfa.clone()).filter(|claim| is_invalid(&claim.part, "1 2 3 4")),
            pdfua: (self.pdfua.clone()).filter(|part| is_invalid(part, "1 2")),
        }
    }

    /// Returns `true` when the file claims PDF/UA-1.
    pub fn is_pdfua1(&self) -> bool {
        self.pdfua.as_deref() == Some("1")
    }

    fn namespaces(&self) -> Vec<&'static str> {
        let pdfa = self.pdfa.as_ref().map(|_| PDFA_ID);
        let pdfua = self.pdfua.as_ref().map(|_| PDFUA_ID);
        pdfa.into_iter().chain(pdfua).gather()
    }
}

/// Writes `doc` to `out` with an incremental update that removes each claim
/// of `broken` from its XMP metadata. The other properties stay, but an empty
/// packet replaces a packet that a reader cannot read without the claim.
///
/// # Errors
///
/// The errors of [`CosDoc::get_object`], [`IncrementalWriter::new`] and
/// [`IncrementalWriter::write_to`], and a limit or a stop of the read.
pub fn remove_claims(
    doc: &CosDoc<'_>,
    broken: &StandardClaims,
    out: &mut dyn Write,
) -> CosResult<()> {
    let mut writer = IncrementalWriter::new(doc)?;
    if let Some((r, mut dict, text)) = packet_without(doc, broken)? {
        dict.remove(b"Filter");
        dict.remove(b"DecodeParms");
        writer.set_stream(r, dict, text.into_bytes());
    }
    writer.write_to(out)
}

/// Returns each claim of `doc` that a PDF with the pages of `doc` and of
/// `other` cannot make. `other` must make the claim, and its output intent
/// must be for the same number of color channels.
///
/// # Errors
///
/// The errors of [`StandardClaims::of`].
pub fn unshared_claims(doc: &CosDoc<'_>, other: &CosDoc<'_>) -> CosResult<StandardClaims> {
    let own = StandardClaims::of(doc)?;
    let claims = StandardClaims::of(other)?;
    let channels = intent_channels(other)?;
    let same_intent = channels.is_none() || channels == intent_channels(doc)?;
    let covers = |own: &PdfAClaim| {
        same_intent && claims.pdfa.as_ref().is_some_and(|other| other.covers(own))
    };
    let invalid = own.invalid();
    Ok(StandardClaims {
        pdfa: (invalid.pdfa).or(own.pdfa.filter(|own| !covers(own))),
        pdfua: (invalid.pdfua).or(own.pdfua.filter(|own| claims.pdfua.as_ref() != Some(own))),
    })
}

/// A PDF/UA claim needs a PDF that is `tagged` as a whole.
#[inline(never)]
pub(crate) fn shared_packet<'d, 's: 'd>(
    doc: &CosDoc<'s>,
    others: impl Iterator<Item = &'d CosDoc<'s>>,
    tagged: bool,
) -> Result<Option<String>> {
    let mut broken = StandardClaims::default();
    if !tagged {
        broken.pdfua = StandardClaims::of(doc)?.pdfua;
    }
    for other in others {
        let unshared = unshared_claims(doc, other)?;
        broken.pdfa = broken.pdfa.or(unshared.pdfa);
        broken.pdfua = broken.pdfua.or(unshared.pdfua);
    }
    if broken == StandardClaims::default() {
        return Ok(None);
    }
    Ok(packet_without(doc, &broken)?.map(|(_, _, text)| text))
}

fn packet_without(
    doc: &CosDoc<'_>,
    broken: &StandardClaims,
) -> Result<Option<(ObjRef, Dict, String)>> {
    let overlay = Overlay::new(doc);
    let Some((r, packet)) = overlay.stream(doc.catalog()?.get(b"Metadata"))? else {
        return Ok(None);
    };
    let data = skip_damage(overlay.decode(&packet))?.unwrap_or_default();
    let clean = |text: &str| -> Result<Option<String>> {
        let text = Xmp::without(text, &broken.namespaces(), doc.limits());
        let Some(text) = skip_damage(text)? else {
            return Ok(None);
        };
        let left = StandardClaims::in_packet(text.as_bytes(), doc.limits())?;
        let is_clean = (left.pdfa.is_none() || broken.pdfa.is_none())
            && (left.pdfua.is_none() || broken.pdfua.is_none());
        Ok(is_clean.then_some(text))
    };
    let mut text = match decode(&data) {
        Ok(text) => clean(&text)?,
        Err(_) => None,
    };
    if text.is_none() {
        text = clean(&plain_packet(&data))?;
    }
    let text = text.unwrap_or_else(|| new_packet(""));
    Ok(Some((r, packet.dict, text)))
}

fn intent_channels(doc: &CosDoc<'_>) -> Result<Option<i64>> {
    let overlay = Overlay::new(doc);
    let intents = overlay.array(doc.catalog()?.get(b"OutputIntents"))?;
    for intent in intents.unwrap_or_default() {
        let intent = overlay.dict(Some(&intent))?.unwrap_or_default();
        if let Some((_, profile)) = overlay.stream(intent.get(b"DestOutputProfile"))? {
            let channels = overlay.object(profile.dict.get(b"N"))?;
            return Ok(channels.and_then(|channels| channels.as_int()));
        }
    }
    Ok(None)
}
