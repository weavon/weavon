mod frap;
mod ingramspark;
mod kdp;
mod plos;
mod scotus;
mod uspto;
mod validators;

use crate::pack::DestinationPack;

/// The destinations that the crate knows.
pub const BUILTIN_PACKS: &[DestinationPack<'static>] = &[
    ingramspark::PACK,
    kdp::PACK,
    uspto::PACK,
    scotus::PACK,
    frap::PACK,
    plos::PACK,
    validators::FACTUR_X,
    validators::XRECHNUNG,
    validators::PEPPOL_BIS3,
    validators::VERAPDF_PDFA,
    validators::EPUBCHECK,
];

/// The destination with this name, for example `kdp`.
#[must_use]
pub fn builtin_pack(id: &str) -> Option<&'static DestinationPack<'static>> {
    BUILTIN_PACKS.iter().find(|pack| pack.id == id)
}
