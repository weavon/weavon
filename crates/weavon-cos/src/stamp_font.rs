use crate::gather::{Gather as _, one};
use std::collections::BTreeMap;
use std::fmt;

use weavon_core::shared::sha256;

use crate::error::{Fault, Result};
use crate::filters::flate_encode;
use crate::font::{Font, StandardFont};
use crate::geometry::number;
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::output::{push_hex4, push_u64};
use crate::overlay::{Node, Overlay, Stream};
use crate::sort::sorted_by;

/// The font of a text stamp.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum StampFont {
    /// A standard font that the file names but does not hold. PDF/A and
    /// PDF/UA need each font in the file, so use
    /// [`StampFont::Embedded`] for such a file.
    Standard(StandardFont),
    /// A font program that the stamp puts in the file.
    Embedded(EmbeddedFont),
}

impl From<StandardFont> for StampFont {
    fn from(font: StandardFont) -> Self {
        StampFont::Standard(font)
    }
}

/// A TrueType or CFF font program for a text stamp, with the glyph and the
/// advance width of each character of the stamp text. The stamp puts it
/// in the file as a `Type0` font with the `Identity-H` encoding (ISO
/// 32000-1, 9.7.4 and 9.7.6), so a code of the text is a glyph ID of the
/// program.
///
/// The lengths are in thousandths of an em.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct EmbeddedFont {
    /// The PostScript name, such as `Arimo-Regular`. The stamp puts a
    /// subset tag of six capital letters before it.
    pub name: String,
    /// The font program, in the form that `format` names.
    pub program: Vec<u8>,
    /// The form of `program`.
    pub format: FontFormat,
    /// The glyph ID and the advance width of each character.
    pub glyphs: BTreeMap<char, (u16, f64)>,
    /// The height above the baseline.
    pub ascent: f64,
    /// The depth below the baseline, as a negative number.
    pub descent: f64,
    /// The height of a capital letter.
    pub cap_height: f64,
    /// The box of the glyphs: left, bottom, right and top.
    pub bbox: [f64; 4],
    /// The angle of italic text in degrees counterclockwise from the
    /// vertical.
    pub italic_angle: f64,
}

impl EmbeddedFont {
    /// Returns the font with no glyph and no metrics.
    #[inline(never)]
    pub fn new(name: impl Into<String>, program: Vec<u8>) -> Self {
        EmbeddedFont {
            name: name.into(),
            program,
            format: FontFormat::TrueType,
            glyphs: BTreeMap::new(),
            ascent: 0.0,
            descent: 0.0,
            cap_height: 0.0,
            bbox: [0.0; 4],
            italic_angle: 0.0,
        }
    }
}

/// The form of the program of an [`EmbeddedFont`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontFormat {
    /// A TrueType font file, for `/FontFile2` of a `CIDFontType2` font.
    TrueType,
    /// A bare CID-keyed `CFF ` table whose CIDs are its glyph IDs, for
    /// `/FontFile3` of a `CIDFontType0` font.
    Cff,
}

impl fmt::Debug for EmbeddedFont {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmbeddedFont")
            .field("name", &self.name)
            .field("program", &format_args!("{} bytes", self.program.len()))
            .field("glyphs", &self.glyphs.len())
            .finish_non_exhaustive()
    }
}

pub(crate) struct Lettering {
    pub(crate) font: Object,
    pub(crate) encoded: PdfString,
    pub(crate) width: f64,
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
}

fn no_glyph() -> Fault {
    Fault::invalid(cold!(
        "the font has no glyph for a character of the stamp text"
    ))
}

impl StampFont {
    #[inline(never)]
    pub(crate) fn letter(
        &self,
        overlay: &mut Overlay<'_, '_>,
        text: &str,
        size: f64,
    ) -> Result<Lettering> {
        let scale = size / 1000.0;
        match self {
            StampFont::Standard(font) => {
                let metrics = Font::standard(*font);
                let encoded = metrics.encode(text).ok_or_else(no_glyph)?;
                let r = overlay.add(Node::Object(Object::Dict(font.dict())))?;
                Ok(Lettering {
                    font: Object::Ref(r),
                    width: metrics.text_width(&encoded) * scale,
                    ascent: metrics.ascent * scale,
                    descent: metrics.descent * scale,
                    encoded: PdfString::literal(encoded),
                })
            }
            StampFont::Embedded(font) => font.letter(overlay, text, scale),
        }
    }
}

impl EmbeddedFont {
    #[inline(never)]
    fn letter(&self, overlay: &mut Overlay<'_, '_>, text: &str, scale: f64) -> Result<Lettering> {
        let font = self.embed(overlay)?;
        let mut encoded = Vec::with_capacity(text.len() * 2);
        let mut width = 0.0;
        for c in text.chars() {
            let &(glyph, advance) = self.glyphs.get(&c).ok_or_else(no_glyph)?;
            encoded.extend(glyph.to_be_bytes());
            width += advance;
        }
        Ok(Lettering {
            font: Object::Ref(font),
            encoded: PdfString::hex(encoded),
            width: width * scale,
            ascent: self.ascent * scale,
            descent: self.descent * scale,
        })
    }

    /// Returns the codes and the widths of the font.
    pub(crate) fn metrics(&self) -> Font {
        Font::glyph_ids(&self.glyphs, self.ascent, self.descent)
    }

    /// Puts the font in the file as a `Type0` font and returns the
    /// reference of its dictionary.
    pub(crate) fn embed(&self, overlay: &mut Overlay<'_, '_>) -> Result<ObjRef> {
        let metrics = [
            self.ascent,
            self.descent,
            self.cap_height,
            self.italic_angle,
        ];
        let mut numbers = metrics
            .iter()
            .chain(&self.bbox)
            .chain(self.glyphs.values().map(|(_, width)| width));
        if self.program.is_empty() || !numbers.all(|value| value.is_finite()) {
            return Err(Fault::invalid(cold!(
                "the stamp font has no program or a number that is not finite"
            )));
        }
        let name = Name::from(self.tagged_name().as_str());
        let mut program = Dict::new();
        program.insert_name("Filter", "FlateDecode");
        let (file, cid_type) = match self.format {
            FontFormat::Cff => {
                program.insert_name("Subtype", "CIDFontType0C");
                ("FontFile3", "CIDFontType0")
            }
            FontFormat::TrueType => {
                program.set("Length1", Object::Int(self.program.len() as i64));
                ("FontFile2", "CIDFontType2")
            }
        };
        let program = Stream::owned(program, flate_encode(&self.program)?);
        let program = overlay.add(Node::Stream(program))?;
        let mut descriptor = Dict::new();
        descriptor.insert_name("Type", "FontDescriptor");
        descriptor.set("FontName", Object::Name(name.clone()));
        descriptor.set("Flags", Object::Int(4));
        descriptor.set("FontBBox", Object::Array(self.bbox.map(number).to_vec()));
        descriptor.set("ItalicAngle", number(self.italic_angle));
        descriptor.set("Ascent", number(self.ascent));
        descriptor.set("Descent", number(self.descent));
        descriptor.set("CapHeight", number(self.cap_height));
        descriptor.set("StemV", Object::Int(80));
        descriptor.insert(file, Object::Ref(program));
        let descriptor = overlay.add(Node::Object(Object::Dict(descriptor)))?;
        let mut system = Dict::new();
        system.set("Registry", Object::String(PdfString::literal("Adobe")));
        system.set("Ordering", Object::String(PdfString::literal("Identity")));
        system.set("Supplement", Object::Int(0));
        let by_glyph = self.by_glyph();
        let widths = by_glyph
            .iter()
            .flat_map(|&(glyph, _, width)| {
                [
                    Object::Int(i64::from(glyph)),
                    Object::Array(vec![number(width)]),
                ]
            })
            .gather();
        let mut cid_font = Dict::new();
        cid_font.insert_name("Type", "Font");
        cid_font.insert_name("Subtype", cid_type);
        cid_font.set("BaseFont", Object::Name(name.clone()));
        cid_font.set("CIDSystemInfo", Object::Dict(system));
        cid_font.set("FontDescriptor", Object::Ref(descriptor));
        cid_font.set("W", Object::Array(widths));
        if self.format == FontFormat::TrueType {
            cid_font.insert_name("CIDToGIDMap", "Identity");
        }
        let cid_font = overlay.add(Node::Object(Object::Dict(cid_font)))?;
        let mut cmap = Dict::new();
        cmap.insert_name("Filter", "FlateDecode");
        let cmap = Stream::owned(cmap, flate_encode(&to_unicode(&by_glyph))?);
        let to_unicode = overlay.add(Node::Stream(cmap))?;
        let mut font = Dict::new();
        font.insert_name("Type", "Font");
        font.insert_name("Subtype", "Type0");
        font.set("BaseFont", Object::Name(name));
        font.insert_name("Encoding", "Identity-H");
        font.set("DescendantFonts", Object::Array(one(Object::Ref(cid_font))));
        font.set("ToUnicode", Object::Ref(to_unicode));
        overlay.add(Node::Object(Object::Dict(font)))
    }

    fn by_glyph(&self) -> Vec<(u16, char, f64)> {
        let mut out: Vec<(u16, char, f64)> = self
            .glyphs
            .iter()
            .map(|(&c, &(glyph, width))| (glyph, c, width))
            .collect();
        out = sorted_by(out, |a, b| a.0.cmp(&b.0));
        out.dedup_by_key(|entry| entry.0);
        out
    }

    /// See ISO 32000-1, 9.6.4.
    fn tagged_name(&self) -> String {
        let tag: String = sha256(&self.program)[..6]
            .iter()
            .map(|byte| char::from(b'A' + byte % 26))
            .collect();
        let base: String = self
            .name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(48)
            .collect();
        if base.is_empty() {
            return format!("{tag}+Font");
        }
        format!("{tag}+{base}")
    }
}

/// See ISO 32000-1, 9.10.3.
fn to_unicode(by_glyph: &[(u16, char, f64)]) -> Vec<u8> {
    let mut out = cold!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n"
    )
    .as_bytes()
    .to_vec();
    for block in by_glyph.chunks(100) {
        push_u64(&mut out, block.len() as u64);
        out.extend_from_slice(b" beginbfchar\n");
        for &(glyph, c, _) in block {
            out.push(b'<');
            push_hex4(&mut out, glyph);
            out.extend_from_slice(b"> <");
            for unit in c.encode_utf16(&mut [0; 2]) {
                push_hex4(&mut out, *unit);
            }
            out.extend_from_slice(b">\n");
        }
        out.extend_from_slice(b"endbfchar\n");
    }
    out.extend_from_slice(
        cold!("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n").as_bytes(),
    );
    out
}
