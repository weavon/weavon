use std::io::Write;

use super::xml::Xmp;
use super::{follow, list_of, value_of};
use crate::doc::CosDoc;
use crate::error::Result;
use crate::incremental::IncrementalWriter;
use crate::object::Indirect;

pub(super) const PDFA_ID: &str = "http://www.aiim.org/pdfa/ns/id/";
const PDFUA_ID: &str = "http://www.aiim.org/pdfua/ns/id/";

/// The standards that the XMP metadata of a file claims. A packet that
/// cannot be read makes no claim.
struct Claims {
    pdfa: Option<PdfA>,
    /// The part of PDF/UA.
    pdfua: Option<String>,
}

struct PdfA {
    part: String,
    conformance: String,
}

impl PdfA {
    /// Returns `true` when a file that satisfies `self` satisfies `other`.
    fn covers(&self, other: &PdfA) -> bool {
        let rank = |level: &str| ["B", "U", "A"].iter().position(|&known| known == level);
        let (own, needed) = (rank(&self.conformance), rank(&other.conformance));
        self.part == other.part
            && (self.conformance == other.conformance || (needed.is_some() && own > needed))
    }
}

impl Claims {
    fn of(doc: &CosDoc<'_>) -> Result<Self> {
        let xmp = Xmp::of(doc, &doc.catalog()?)?.unwrap_or_default();
        let text = |namespace, name| xmp.get(namespace, name).map(str::to_owned);
        Ok(Claims {
            pdfa: text(PDFA_ID, "part").map(|part| PdfA {
                part,
                conformance: text(PDFA_ID, "conformance").unwrap_or_default(),
            }),
            pdfua: text(PDFUA_ID, "part"),
        })
    }
}

/// Returns `true` when the XMP metadata of `doc` claims a part of PDF/A or
/// PDF/UA. Both standards need each font of the text in the file.
pub(crate) fn needs_embedded_fonts(doc: &CosDoc<'_>) -> Result<bool> {
    let claims = Claims::of(doc)?;
    Ok(claims.pdfa.is_some() || claims.pdfua.is_some())
}

/// Returns `true` when the XMP metadata of `doc` claims PDF/UA-1. A packet
/// that cannot be read makes no claim.
///
/// # Errors
///
/// The errors of [`CosDoc::get_object`] and [`CosDoc::decode_stream`]. A
/// stream with damaged data makes no claim.
pub fn claims_pdfua1(doc: &CosDoc<'_>) -> Result<bool> {
    Ok(Claims::of(doc)?.pdfua.as_deref() == Some("1"))
}

/// Returns an XMP packet with the PDF/A claim of `doc` and no other
/// property, or `None` when `doc` does not claim PDF/A-1, PDF/A-2 or PDF/A-3.
///
/// # Errors
///
/// The errors of [`claims_pdfua1`].
pub fn pdfa_packet(doc: &CosDoc<'_>) -> Result<Option<String>> {
    let claim = Claims::of(doc)?.pdfa.filter(|claim| {
        ["1", "2", "3"].contains(&&*claim.part) && ["A", "B", "U"].contains(&&*claim.conformance)
    });
    Ok(claim.map(|PdfA { part, conformance }| {
        format!(
            "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
             <rdf:Description rdf:about=\"\" xmlns:pdfaid=\"{PDFA_ID}\">\
             <pdfaid:part>{part}</pdfaid:part>\
             <pdfaid:conformance>{conformance}</pdfaid:conformance>\
             </rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>"
        )
    }))
}

/// Writes `doc` to `out` with an incremental update that removes the PDF/UA
/// claim from its XMP metadata. The other properties stay.
///
/// # Errors
///
/// [`CosError::Malformed`](crate::CosError::Malformed) when the metadata is
/// not an XMP packet, and the errors of [`IncrementalWriter::new`] and
/// [`IncrementalWriter::write_to`].
pub fn remove_pdfua_claim(doc: &CosDoc<'_>, out: &mut dyn Write) -> Result<()> {
    let mut writer = IncrementalWriter::new(doc)?;
    let catalog = doc.catalog()?;
    if let Some((Some(r), Indirect::Stream(packet))) = follow(doc, catalog.get(b"Metadata"))? {
        let text = Xmp::without(&doc.decode_stream(&packet)?, &[PDFUA_ID], doc.limits())?;
        let mut dict = packet.dict;
        for key in ["Filter", "DecodeParms"] {
            dict.remove(key.as_bytes());
        }
        writer.set_stream(r, dict, text.into_bytes());
    }
    writer.write_to(out)
}

/// Returns the XMP packet of `doc` without each claim that a file of
/// `others` does not make, or `None` when the packet can stay. The output
/// intent of `doc` must also apply to the colors of the others.
pub(crate) fn shared_packet<'d, 's: 'd>(
    doc: &CosDoc<'s>,
    others: impl Iterator<Item = &'d CosDoc<'s>>,
) -> Result<Option<String>> {
    let own = Claims::of(doc)?;
    let channels = intent_channels(doc)?;
    let (mut keeps_pdfa, mut keeps_pdfua) = (true, true);
    for other in others {
        let claims = Claims::of(other)?;
        let pdfa = own.pdfa.as_ref().zip(claims.pdfa);
        keeps_pdfua &= claims.pdfua == own.pdfua;
        keeps_pdfa &= pdfa.is_some_and(|(own, other)| other.covers(own))
            && intent_channels(other)?.is_none_or(|other| Some(other) == channels);
    }
    let mut stale = Vec::new();
    if own.pdfa.is_some() && !keeps_pdfa {
        stale.push(PDFA_ID);
    }
    if own.pdfua.is_some() && !keeps_pdfua {
        stale.push(PDFUA_ID);
    }
    if stale.is_empty() {
        return Ok(None);
    }
    let Some((_, Indirect::Stream(packet))) = follow(doc, doc.catalog()?.get(b"Metadata"))? else {
        return Ok(None);
    };
    Xmp::without(&doc.decode_stream(&packet)?, &stale, doc.limits()).map(Some)
}

/// The number of channels of the ICC profile of the output intent.
fn intent_channels(doc: &CosDoc<'_>) -> Result<Option<i64>> {
    for intent in list_of(doc, &doc.catalog()?, b"OutputIntents")? {
        let Some((_, Indirect::Object(intent))) = follow(doc, Some(&intent))? else {
            continue;
        };
        let profile = intent
            .as_dict()
            .and_then(|dict| dict.get(b"DestOutputProfile"));
        if let Some((_, Indirect::Stream(profile))) = follow(doc, profile)? {
            return Ok(value_of(doc, &profile.dict, b"N")?.and_then(|n| n.as_int()));
        }
    }
    Ok(None)
}
