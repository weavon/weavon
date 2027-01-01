use super::*;
use weavon_font::EmbeddingMethod;
use weavon_typeset::font::{Codes, FontId};

mod layers;
mod pictures;

#[derive(Default)]
pub(in super::super) struct GlyphMaps(Vec<GlyphMap>);

struct GlyphMap {
    font: FontId,
    name: String,
    subset_codes: Vec<u16>,
}

impl GlyphMaps {
    pub(super) fn insert(&mut self, font: FontId, map: &GidMap) {
        let mut name = String::new();
        push_font_name(&mut name, font);
        let glyphs = map.keys().last();
        let mut subset_codes = vec![0; glyphs.map_or(0, |last| usize::from(last.0) + 1)];
        for (glyph, &code) in map {
            if let Some(place) = subset_codes.get_mut(usize::from(glyph.0)) {
                *place = code;
            }
        }
        self.0.retain(|known| known.font != font);
        self.0.put(GlyphMap {
            font,
            name,
            subset_codes,
        });
    }

    pub(super) fn push_literal(&self, out: &mut Vec<u8>, font: FontId, glyphs: &[u16]) {
        out.push(b'(');
        if matches!(font, FontId::Pictures(_)) {
            for &glyph in glyphs {
                push_escaped(out, glyph as u8);
            }
        } else {
            let map = self.0.iter().find(|map| map.font == font);
            for &glyph in glyphs {
                let [high, low] = map.map_or(glyph, |map| map.code(glyph)).to_be_bytes();
                if needs_escape(high) || needs_escape(low) {
                    push_escaped(out, high);
                    push_escaped(out, low);
                } else {
                    out.extend_from_slice(&[high, low]);
                }
            }
        }
        out.push(b')');
    }
}

impl GlyphMap {
    #[inline(always)]
    fn code(&self, glyph: u16) -> u16 {
        self.subset_codes
            .get(usize::from(glyph))
            .copied()
            .unwrap_or(0)
    }
}

fn hex_value(digits: &[u8]) -> u16 {
    digits.iter().fold(0, |value, digit| {
        let digit = char::from(*digit).to_digit(16).unwrap_or(0);
        value << 4 | digit as u16
    })
}

#[inline(always)]
fn needs_escape(byte: u8) -> bool {
    matches!(byte, b'(' | b')' | b'\\' | b'\r')
}

/// Writes one byte of a literal string. A reader changes a carriage return
/// that has no escape to a line feed.
fn push_escaped(out: &mut Vec<u8>, byte: u8) {
    match byte {
        b'(' | b')' | b'\\' => out.extend([b'\\', byte]),
        b'\r' => out.extend(b"\\r"),
        _ => out.push(byte),
    }
}

/// The kind of an embedded font program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Program {
    /// A TrueType font (`/FontFile2`, `CIDFontType2`).
    TrueType,
    /// A bare CFF table (`/FontFile3 /CIDFontType0C`, `CIDFontType0`).
    Cff,
    /// A whole OpenType font with CFF outlines (`/FontFile3 /OpenType`,
    /// `CIDFontType0`).
    OpenType,
}

/// The PDF objects of one embedded font program.
pub(super) struct FaceObjects {
    pub(super) program: u32,
    pub(super) to_unicode: u32,
    pub(super) widths: String,
    pub(super) kind: Program,
    /// The subset prefix and the PostScript name, for example
    /// `ABCDEF+Arimo-Regular`.
    pub(super) name: String,
    pub(super) bbox: [i64; 4],
    pub(super) ascent: i64,
    pub(super) descent: i64,
    pub(super) cap_height: i64,
    pub(super) italic_angle: f64,
    /// The subset glyph ID of each glyph, or `None` when the IDs stay.
    pub(super) map: Option<GidMap>,
    /// The `/CIDSystemInfo` dictionary: the character collection of a
    /// CID-keyed CFF face, else `Adobe-Identity-0`.
    pub(super) system_info: String,
}

/// Returns the `/CIDSystemInfo` dictionary of a character collection.
pub(super) fn cid_system_info(info: Option<CidSystemInfo>) -> String {
    let info = info.unwrap_or_else(|| CidSystemInfo {
        registry: "Adobe".to_owned(),
        ordering: "Identity".to_owned(),
        supplement: 0,
    });
    let mut out = String::from("<< /Registry ");
    push_literal(&mut out, info.registry.as_bytes());
    out.push_str(" /Ordering ");
    push_literal(&mut out, info.ordering.as_bytes());
    out.push_str(" /Supplement ");
    push_i64(&mut out, info.supplement);
    out.push_str(" >>");
    out
}

pub(super) struct WrittenFonts {
    pub(super) entries: String,
    pub(super) maps: GlyphMaps,
}

/// Writes the fonts of each used resource. Returns the font resource
/// entries and the glyph map of each resource name.
pub(super) fn write_fonts(
    file: &mut PdfFile,
    fonts: &Fonts,
    context: &mut Context,
) -> Result<WrittenFonts> {
    let mut entries = String::new();
    let mut maps = GlyphMaps::default();
    let mut embedded: Vec<Option<FaceObjects>> = fonts.faces.iter().map(|_| None).collect();
    for variant in &fonts.variants {
        context.check_deadline()?;
        let Some(face) = fonts.faces.get(variant.face) else {
            continue;
        };
        let mut resource = String::new();
        push_font_name(&mut resource, variant.id);
        if let Codes::Pictures(first) = variant.codes {
            let font = pictures::write_picture_font(file, face, first, context)?;
            push_parts(&mut entries, &[" /", &resource]);
            push_ref(&mut entries, font);
            continue;
        }
        if face.outlined {
            continue;
        }
        let Some(slot) = embedded.get_mut(variant.face) else {
            continue;
        };
        if slot.is_none() {
            *slot = Some(embed_face(file, face, context)?);
        }
        let Some(objects) = slot.as_ref() else {
            continue;
        };
        if let Some(map) = &objects.map {
            maps.insert(variant.id, map);
        }
        let mono = face.mono;
        let bold = variant.bold || face.bold;
        let suffix = match (variant.bold, variant.italic) {
            (true, true) => "-BoldOblique",
            (true, false) => "-Bold",
            (false, true) => "-Oblique",
            (false, false) => "",
        };
        let name = weavon_ast::join_text!(objects.name, suffix);
        let flags = 4
            | u32::from(mono)
            | if variant.italic { 64 } else { 0 }
            | if bold { 0x40000 } else { 0 };
        let angle = if variant.italic {
            -12.0
        } else {
            objects.italic_angle
        };
        let [x1, y1, x2, y2] = objects.bbox;
        let (descriptor, cid, type0) = (file.alloc(), file.alloc(), file.alloc());
        file.object(
            descriptor,
            &say!(
                "<< /Type /FontDescriptor /FontName /{} /Flags {} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV {} /FontWeight {} /{} {} 0 R >>",
                name,
                flags,
                x1,
                y1,
                x2,
                y2,
                Num(angle),
                objects.ascent,
                objects.descent,
                objects.cap_height,
                if bold { 120 } else { 80 },
                if bold { 700 } else { 400 },
                if objects.kind == Program::TrueType {
                    "FontFile2"
                } else {
                    "FontFile3"
                },
                objects.program
            ),
        )?;
        let (subtype, map) = if objects.kind == Program::TrueType {
            ("CIDFontType2", " /CIDToGIDMap /Identity")
        } else {
            ("CIDFontType0", "")
        };
        file.object(
            cid,
            &say!(
                "<< /Type /Font /Subtype /{} /BaseFont /{} /CIDSystemInfo {} /FontDescriptor {} 0 R /W {}{} >>",
                subtype,
                name,
                objects.system_info,
                descriptor,
                objects.widths,
                map
            ),
        )?;
        let direction = if variant.codes == Codes::Upright {
            'V'
        } else {
            'H'
        };
        file.object(
            type0,
            &say!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /{} /Encoding /Identity-{} /DescendantFonts [{} 0 R] /ToUnicode {} 0 R >>",
                name,
                direction,
                cid,
                objects.to_unicode
            ),
        )?;
        push_parts(&mut entries, &[" /", &resource]);
        push_ref(&mut entries, type0);
    }
    Ok(WrittenFonts { entries, maps })
}

/// Returns the first used CFF face that the PDF cannot embed, with the
/// cause: the subsetter refuses its glyphs, or the face is too large to
/// subset and is CID-keyed without one CID for each glyph. The writer then
/// lays out the document again without the face, so the text uses the next
/// face of its fallback chain. A CFF face that this function accepts embeds
/// as a subset, or whole with `W_PDF_FONT_NOT_SUBSET` when it is too
/// large.
pub(in super::super) fn unusable_face(fonts: &Fonts) -> Option<(Arc<FaceData>, FontError)> {
    fonts
        .faces
        .iter()
        .filter(|face| face.data.is_cff() && !face.outlined && !face.used.is_empty())
        .find_map(|face| {
            let data = face.data.face();
            match subset(&data, &face.used) {
                Err(FontError::Overflow(_)) if whole_cff_maps(&data) => None,
                Err(error) => Some((Arc::clone(&face.data), error)),
                Ok(_) => None,
            }
        })
}

/// Returns `true` when the content stream can select each glyph of a
/// whole CFF face: by glyph ID for a name-keyed face, by CID for a
/// CID-keyed face with one CID for each glyph.
pub(super) fn whole_cff_maps(data: &weavon_font::Face<'_>) -> bool {
    !data.is_cid_keyed_cff() || data.cid_map().is_some()
}

/// Writes the font program and the `/ToUnicode` CMap of a face. A face
/// embeds as a subset. [`unusable_face`] accepted each CFF face, so its
/// subset fails only when it is too large for the CFF format: the face then
/// embeds whole with the warning `W_PDF_FONT_NOT_SUBSET`. A face of a
/// collection embeds as a standalone font. The glyphs of a whole CID-keyed
/// CFF face go into the PDF by CID, from the charset of the font. A
/// TrueType face that cannot be subset embeds whole, and also a face that
/// does not permit a subset.
pub(super) fn embed_face(
    file: &mut PdfFile,
    face: &Face,
    context: &mut Context,
) -> Result<FaceObjects> {
    let data = face.data.face();
    let standalone = || -> Result<Vec<u8>> {
        data.standalone_sfnt()
            .map(std::borrow::Cow::into_owned)
            .map_err(|error| {
                pdf_err(say!(
                    "The embedded PDF engine cannot extract a font face: {}.",
                    error
                ))
            })
    };
    let upem = i64::from(data.units_per_em().max(1));
    let scale = |value: i64| value.wrapping_mul(1000).checked_div(upem).unwrap_or(0);
    // The widths and the `/ToUnicode` CMap of the used glyphs, by the code
    // that the content stream gives for each glyph.
    let coded = |code: &dyn Fn(GlyphId) -> u16| -> (Vec<(u16, u16)>, Vec<u8>) {
        let mut widths: Vec<(u16, u16)> = face
            .used
            .keys()
            .map(|glyph| (code(*glyph), data.advance(*glyph)))
            .gather();
        let mut text: Vec<(u16, String)> = face
            .used
            .iter()
            .map(|(glyph, chars)| (code(*glyph), chars.iter().collect()))
            .collect();
        widths.sort_cold();
        text.sort_cold();
        (widths, to_unicode_cmap(&text))
    };
    let cff = face.data.is_cff();
    let whole = data.embedding_rights().method() == EmbeddingMethod::WholeFont;
    let (kind, program, map, widths, cmap) = match subset(&data, &face.used) {
        Ok(subset) if !whole => (
            match subset.format {
                SubsetFormat::TrueType => Program::TrueType,
                SubsetFormat::Cff => Program::Cff,
            },
            subset.bytes,
            Some(subset.gid_map),
            subset.widths,
            subset.to_unicode_cmap,
        ),
        result @ (Ok(_) | Err(FontError::Overflow(_))) if cff && whole_cff_maps(&data) => {
            if let Err(error) = result {
                context.emit_diagnostic(
                    Diagnostic::warning(
                        "W_PDF_FONT_NOT_SUBSET",
                        say!(
                            "The font {} cannot be subset ({}), so the PDF embeds the whole font.",
                            face.data
                                .postscript_name()
                                .unwrap_or_else(|| cold!("without a name")),
                            error
                        ),
                    )
                    .with_help(cold!(
                        "Use a font with fewer or simpler glyphs to make the PDF smaller."
                    )),
                );
            }
            match data.cid_map() {
                // The content stream selects the glyphs of a CID-keyed face by CID.
                Some(cids) => {
                    let cid = |glyph: GlyphId| cids.get(usize::from(glyph.0)).copied().unwrap_or(0);
                    let map = GidMap::from_sorted(
                        face.used
                            .keys()
                            .map(|glyph| (*glyph, cid(*glyph)))
                            .collect(),
                    );
                    let (widths, cmap) = coded(&cid);
                    (Program::OpenType, standalone()?, Some(map), widths, cmap)
                }
                None => {
                    let (widths, cmap) = coded(&|glyph| glyph.0);
                    (Program::OpenType, standalone()?, None, widths, cmap)
                }
            }
        }
        // `unusable_face` removed each such face before the writer started.
        Err(error) if cff => {
            return Err(pdf_err(say!(
                "the font {} cannot be subset ({})",
                face.data
                    .postscript_name()
                    .unwrap_or_else(|| cold!("without a name")),
                error
            )));
        }
        _ => {
            let (widths, cmap) = coded(&|glyph| glyph.0);
            (Program::TrueType, standalone()?, None, widths, cmap)
        }
    };
    let digest = sha256_parts(&[&program]);
    let tag: String = digest[..6]
        .iter()
        .map(|byte| char::from(b'A' + byte % 26))
        .collect();
    let base = base_name(&face.data);
    let program_id = file.alloc();
    let to_unicode = file.alloc();
    match kind {
        Program::Cff => file.flate_stream(program_id, " /Subtype /CIDFontType0C", &program)?,
        Program::OpenType => file.flate_stream(program_id, " /Subtype /OpenType", &program)?,
        Program::TrueType => file.flate_stream(
            program_id,
            &weavon_ast::join_text!(" /Length1 ", program.len()),
            &program,
        )?,
    }
    file.flate_stream(to_unicode, "", &cmap)?;
    let metrics = data.metrics();
    let mut bbox = [
        0i64,
        scale(i64::from(metrics.descender)),
        1000,
        scale(i64::from(metrics.ascender)),
    ];
    for glyph in face.used.keys() {
        if let Some(rect) = data.bbox(*glyph) {
            bbox[0] = bbox[0].min(scale(i64::from(rect.x_min)));
            bbox[1] = bbox[1].min(scale(i64::from(rect.y_min)));
            bbox[2] = bbox[2].max(scale(i64::from(rect.x_max)));
            bbox[3] = bbox[3].max(scale(i64::from(rect.y_max)));
        }
    }
    Ok(FaceObjects {
        program: program_id,
        to_unicode,
        widths: w_array(&widths, upem),
        kind,
        name: weavon_ast::join_text!(tag, "+", base),
        bbox,
        ascent: scale(i64::from(metrics.ascender)),
        descent: scale(i64::from(metrics.descender)),
        cap_height: scale(i64::from(if metrics.cap_height > 0 {
            metrics.cap_height
        } else {
            metrics.ascender
        })),
        italic_angle: f64::from(metrics.italic_angle),
        map,
        // A subset uses `Adobe-Identity-0`; a whole CID-keyed face keeps
        // its character collection.
        system_info: cid_system_info(if kind == Program::OpenType {
            data.cid_system_info()
        } else {
            None
        }),
    })
}

fn base_name(face: &FaceData) -> String {
    let name: String = face
        .postscript_name()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(48)
        .collect();
    if name.is_empty() {
        "Font".to_owned()
    } else {
        name
    }
}

/// Returns a CIDFont `/W` array for (glyph ID, advance) pairs in order.
pub(super) fn w_array(widths: &[(u16, u16)], upem: i64) -> String {
    let mut out = String::from("[");
    let mut prev: Option<u16> = None;
    for &(glyph, advance) in widths {
        let width = (i64::from(advance) * 1000 + upem / 2) / upem;
        if prev.is_some_and(|p| p.checked_add(1) == Some(glyph)) {
            out.push(' ');
            push_i64(&mut out, width);
        } else {
            if prev.is_some() {
                out.push_str("] ");
            }
            push_u64(&mut out, u64::from(glyph));
            out.push_str(" [");
            push_i64(&mut out, width);
        }
        prev = Some(glyph);
    }
    if prev.is_some() {
        out.push(']');
    }
    out.push(']');
    out
}

/// Maps the glyph IDs in the hex strings of a content stream to the subset
/// glyph IDs of the current font. The engine writes each content stream,
/// so the strings are hex strings with four digits for each glyph, and a
/// `Tf` operator selects the font before them.
pub(in super::super) fn remap_glyphs(content: &str, maps: &GlyphMaps) -> Vec<u8> {
    let bytes = content.as_bytes();
    let mut out = bytes.to_vec();
    let mut map: Option<&GlyphMap> = None;
    let mut name: &str = "";
    let mut index = 0;
    // A hex string in a dictionary, for example `/ActualText`, is text.
    let mut depth = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'<' if bytes.get(index + 1) == Some(&b'<') => {
                depth += 1;
                index += 2;
            }
            b'>' if bytes.get(index + 1) == Some(&b'>') => {
                depth = depth.saturating_sub(1);
                index += 2;
            }
            b'<' => {
                let end = content
                    .get(index..)
                    .and_then(|s| s.find('>'))
                    .map_or(bytes.len(), |end| index + end);
                if let Some(map) = map.filter(|_| depth == 0)
                    && let Some(digits) = out.get_mut(index + 1..end)
                {
                    for digits in digits.as_chunks_mut::<4>().0 {
                        let code = map.code(hex_value(digits));
                        for (digit, shift) in digits.iter_mut().rev().zip([0, 4, 8, 12]) {
                            *digit = b"0123456789ABCDEF"[usize::from(code >> shift & 0xF)];
                        }
                    }
                }
                index = end + 1;
            }
            b'/' => {
                let start = index + 1;
                let mut end = start;
                while bytes
                    .get(end)
                    .is_some_and(|b| !matches!(b, b' ' | b'\n' | b'/' | b'<' | b'>' | b'[' | b'('))
                {
                    end += 1;
                }
                name = content.get(start..end).unwrap_or("");
                index = end;
            }
            b'T' if bytes.get(index + 1) == Some(&b'f')
                && index.checked_sub(1).and_then(|i| bytes.get(i)) == Some(&b' ')
                && bytes
                    .get(index + 2)
                    .is_none_or(|next| matches!(next, b' ' | b'\n')) =>
            {
                map = maps.0.iter().find(|map| map.name == name);
                index += 2;
            }
            _ => index += 1,
        }
    }
    out
}
