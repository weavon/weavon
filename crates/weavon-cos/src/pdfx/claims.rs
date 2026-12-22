use std::io::Write;

use super::xmp::Xmp;
use super::{follow, list_of, value_of};
use crate::doc::CosDoc;
use crate::error::Result;
use crate::incremental::IncrementalWriter;
use crate::object::{Dict, Indirect, ObjRef, Object};

pub(super) const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
pub(super) const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";

/// The standards that the XMP metadata of a PDF claims.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StandardClaims {
    /// The PDF/A claim.
    pub pdfa: Option<PdfAClaim>,
    /// The part of PDF/UA, for example `1`.
    pub pdfua: Option<String>,
}

/// A PDF/A claim.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfAClaim {
    /// The part of PDF/A, for example `2`.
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
        if !matches!(&**part, "1" | "2" | "3") || !matches!(&**conformance, "A" | "B" | "U") {
            return None;
        }
        Some(format!(
            "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
             <rdf:Description rdf:about=\"\" xmlns:pdfaid=\"{PDFA_ID}\">\
             <pdfaid:part>{part}</pdfaid:part>\
             <pdfaid:conformance>{conformance}</pdfaid:conformance>\
             </rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>"
        ))
    }
}

impl StandardClaims {
    /// Reads the claims of `doc`. A packet that cannot be read makes no
    /// claim.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::get_object`] and [`CosDoc::decode_stream`]. A
    /// stream with damaged data makes no claim.
    pub fn of(doc: &CosDoc<'_>) -> Result<Self> {
        let xmp = Xmp::of(doc, &doc.catalog()?)?.unwrap_or_default();
        let text = |namespace, name| xmp.get(namespace, name).map(str::to_owned);
        Ok(StandardClaims {
            pdfa: text(PDFA_ID, "part").map(|part| PdfAClaim {
                part,
                conformance: text(PDFA_ID, "conformance").unwrap_or_default(),
            }),
            pdfua: text(PDFUA_ID, "part"),
        })
    }

    /// Returns `true` when the file claims PDF/UA-1.
    pub fn is_pdfua1(&self) -> bool {
        self.pdfua.as_deref() == Some("1")
    }

    fn namespaces(&self) -> Vec<&'static str> {
        let pdfa = self.pdfa.as_ref().map(|_| PDFA_ID);
        let pdfua = self.pdfua.as_ref().map(|_| PDFUA_ID);
        pdfa.into_iter().chain(pdfua).collect()
    }
}

/// Writes `doc` to `out` with an incremental update that removes each claim
/// of `broken` from its XMP metadata. The other properties stay.
///
/// # Errors
///
/// [`CosError::Malformed`](crate::CosError::Malformed) when the metadata is
/// not an XMP packet, and the errors of [`CosDoc::get_object`],
/// [`CosDoc::decode_stream`], [`IncrementalWriter::new`] and
/// [`IncrementalWriter::write_to`].
pub fn remove_claims(doc: &CosDoc<'_>, broken: &StandardClaims, out: &mut dyn Write) -> Result<()> {
    let mut writer = IncrementalWriter::new(doc)?;
    if let Some((Some(r), mut dict, text)) = packet_without(doc, broken)? {
        for key in [&b"Filter"[..], b"DecodeParms"] {
            dict.remove(key);
        }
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
pub fn unshared_claims(doc: &CosDoc<'_>, other: &CosDoc<'_>) -> Result<StandardClaims> {
    let own = StandardClaims::of(doc)?;
    let claims = StandardClaims::of(other)?;
    let channels = intent_channels(other)?;
    let same_intent = channels.is_none() || channels == intent_channels(doc)?;
    let covers = |own: &PdfAClaim| {
        same_intent && claims.pdfa.as_ref().is_some_and(|other| other.covers(own))
    };
    Ok(StandardClaims {
        pdfa: own.pdfa.filter(|own| !covers(own)),
        pdfua: own.pdfua.filter(|own| claims.pdfua.as_ref() != Some(own)),
    })
}

/// Returns the XMP packet of `doc` without each claim that a file of
/// `others` does not share, or `None` when the packet can stay. A PDF/UA
/// claim needs a PDF that is `tagged` as a whole.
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

/// Returns the reference and the dictionary of the XMP metadata of `doc`, and
/// the packet without the claims of `broken`.
fn packet_without(
    doc: &CosDoc<'_>,
    broken: &StandardClaims,
) -> Result<Option<(Option<ObjRef>, Dict, String)>> {
    let Some((r, Indirect::Stream(packet))) = follow(doc, doc.catalog()?.get(b"Metadata"))? else {
        return Ok(None);
    };
    let data = doc.decode_stream(&packet)?;
    let text = Xmp::without(&data, &broken.namespaces(), doc.limits())?;
    Ok(Some((r, packet.dict, text)))
}

fn intent_channels(doc: &CosDoc<'_>) -> Result<Option<i64>> {
    for intent in list_of(doc, &doc.catalog()?, b"OutputIntents")? {
        if let Some((_, Indirect::Object(Object::Dict(intent)))) = follow(doc, Some(&intent))?
            && let Some((_, Indirect::Stream(profile))) =
                follow(doc, intent.get(b"DestOutputProfile"))?
        {
            return Ok(value_of(doc, &profile.dict, b"N")?.and_then(|n| n.as_int()));
        }
    }
    Ok(None)
}
