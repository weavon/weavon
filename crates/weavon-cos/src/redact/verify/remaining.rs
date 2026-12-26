use crate::map::CosSet;

use super::Check;
use crate::content::{Item, Unused};
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::object::{Dict, ObjRef, Object};
use crate::overlay::{Data, Node, Overlay, Stream};
use crate::redact::names::{Names, is_shown_text};
use crate::redact::pattern::{self, Pattern};
use crate::redact::uses::{Uses, is_content};
use crate::redact::{RedactTarget, cmap_text, image, markup, packet, plain, walk};
use crate::stream::Codec;
use crate::text;

/// The result of [`remaining_text`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RemainingText {
    /// Each text of the file without the matches of the targets. A zero width space stands where
    /// a markup, a character reference or a character that is possibly no text divides a word. A
    /// reader shows no space there. A match can go across that place or end there. To count a
    /// match one time, look for it in the text with these spaces and in the text without them.
    /// Then join the matches that overlap. A text that has more than one reading comes one time
    /// for each reading.
    pub texts: Vec<String>,
    /// `true` when the file holds a match of a target.
    pub holds_target: bool,
    /// The streams that do not decode or parse. A text can be in them. A stream is also here when
    /// the names of a color profile in it have too many bytes.
    pub unchecked: Vec<ObjRef>,
    /// The attached files that are not text, such as a ZIP archive or an
    /// image. The texts have only the runs of characters in their data. A run
    /// in UTF-16 is text of the Latin, Greek or Cyrillic script.
    pub binary_files: Vec<ObjRef>,
}

/// The result of [`audit_text`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfAudit {
    /// The texts of the file.
    pub text: RemainingText,
    /// The data of each JPEG image, with the stream that holds it.
    pub jpegs: Vec<(ObjRef, Vec<u8>)>,
    /// The data of each XMP packet that is no attached file, with its stream.
    pub packets: Vec<(ObjRef, Vec<u8>)>,
}

pub(super) struct Reader<'p> {
    names: Names<'p>,
    name_texts: CosSet<String>,
    texts: Vec<String>,
    holds_target: bool,
    binary_files: Vec<ObjRef>,
    audit: Option<PdfAudit>,
}

impl Reader<'_> {
    pub(super) fn glyphs(&mut self, glyphs: &[walk::Glyph]) {
        self.texts.push(walk::joined(glyphs));
    }

    pub(super) fn content(&mut self, items: &[Item], unused: &Unused, data: &[u8]) -> Option<()> {
        for item in items {
            match item {
                Item::Op { operands, operator } => operands
                    .iter()
                    .filter(|operand| !is_shown_text(operator, operand))
                    .for_each(|operand| self.object(operand)),
                Item::Image { dict, .. } => self.dict(dict),
            }
        }
        unused
            .operands
            .iter()
            .for_each(|unused| self.object(unused));
        for unused in unused.texts(data) {
            let mut patterns = self.names.patterns.iter();
            self.holds_target |= patterns.any(|one| pattern::in_bytes(one, unused));
            self.texts.extend(plain::read(unused)?.texts);
        }
        Some(())
    }

    pub(super) fn object(&mut self, object: &Object) {
        match object {
            Object::Name(name) => {
                self.holds_target |= self.names.remains(name);
                self.name_texts.extend(self.names.changeable_text(name));
            }
            Object::String(string) => {
                let mut patterns = self.names.patterns.iter();
                self.holds_target |= patterns.any(|one| pattern::in_bytes(one, &string.bytes));
                // A string can be a rich text (ISO 32000-1, 12.7.3.4).
                let text = text::decode(&string.bytes);
                self.texts.extend(markup::shown_in_string(&text));
            }
            Object::Array(items) => items.iter().for_each(|item| self.object(item)),
            Object::Dict(dict) => self.dict(dict),
            _ => {}
        }
    }

    fn dict(&mut self, dict: &Dict) {
        for (key, value) in dict.iter() {
            self.object(&Object::Name(key.clone()));
            self.object(value);
        }
    }
}

/// Reads the text of the newest revision of `doc`. This is the text that the
/// pages, the forms, the annotations, the tiling patterns, the soft masks and
/// the glyph descriptions show, each string of an object or of a content
/// stream, and each name that [`redact_pdf`](crate::redact_pdf) can change.
/// It is also the text of the comments of content streams and character maps,
/// of the XMP metadata, of the application and comment segments of the images,
/// and of each other stream, such as a script, an XFA form or an attached
/// file. The text of a font program and the samples of an image, a function
/// or a shading are not in the result.
///
/// Use this function to find text for new targets, and to check a file that
/// [`redact_pdf`](crate::redact_pdf) wrote. A target can thus be a word of the
/// PDF syntax, such as `Page`. [`verify_redaction`](crate::verify_redaction)
/// also reads the bytes of the file and each earlier revision. A
/// [`RedactTarget::Region`] has no effect.
///
/// # Errors
///
/// [`CosError::Invalid`] for a text target with no character other than
/// whitespace, and the errors of a read of the pages and of the limits.
pub fn remaining_text(doc: &CosDoc<'_>, targets: &[RedactTarget]) -> Result<RemainingText> {
    Ok(read(doc, targets, None)?.text)
}

/// Reads the text of [`remaining_text`], and the data of each JPEG image and of each XMP
/// packet.
///
/// # Errors
///
/// The errors of a read of the pages and of the limits.
pub fn audit_text(doc: &CosDoc<'_>) -> Result<PdfAudit> {
    read(doc, &[], Some(PdfAudit::default()))
}

fn read(doc: &CosDoc<'_>, targets: &[RedactTarget], audit: Option<PdfAudit>) -> Result<PdfAudit> {
    let mut patterns = Vec::new();
    for target in targets {
        if let RedactTarget::Text { text, ignore_case } = target {
            patterns.push(Pattern::new(text, *ignore_case).ok_or(CosError::Invalid(
                "a text target has no character other than whitespace",
            ))?);
        }
    }
    let overlay = Overlay::new(doc);
    let mut names = Names::new(&patterns, doc.limits());
    let reachable = names.read(&overlay)?;
    let uses = Uses::read(&overlay, &reachable)?;
    let mut check = Check {
        patterns: &patterns,
        texts: (0..patterns.len()).collect(),
        reader: Some(Reader {
            names,
            name_texts: CosSet::new(),
            texts: Vec::new(),
            holds_target: false,
            binary_files: Vec::new(),
            audit,
        }),
        ..Check::default()
    };
    check.pages(doc)?;
    for r in reachable {
        overlay.limits().check()?;
        match overlay.get(r)? {
            Node::Object(object) => check.object(r, &object),
            Node::Stream(stream) => check.undrawn_stream(&overlay, r, &stream, &uses)?,
        }
    }
    if let Some(info) = overlay.info() {
        check.object(ObjRef::new(0, 0), info);
    }
    let Some(mut reader) = check.reader else {
        return Ok(PdfAudit::default());
    };
    let mut holds_target = reader.holds_target || !check.leaks.is_empty();
    reader.texts.extend(reader.name_texts.into_sorted_vec());
    for text in &mut reader.texts {
        let mut patterns_of_text = patterns.iter();
        if patterns_of_text.any(|pattern| pattern::in_text(pattern, text)) {
            holds_target = true;
            *text = pattern::scrub(&patterns, text)
                .or_else(|| pattern::scrub_xml(&patterns, text))
                .unwrap_or_default();
        }
    }
    let mut seen: CosSet<String> = reader.texts.iter().cloned().collect();
    let mut shadows = Vec::new();
    for text in &reader.texts {
        for mut shadow in pattern::canonical_shadow(text) {
            if patterns
                .iter()
                .any(|pattern| pattern::contains(pattern, &shadow))
            {
                holds_target = true;
                shadow = pattern::scrub(&patterns, &shadow).unwrap_or_default();
            }
            if !shadow.is_empty() && seen.insert(shadow.clone()) {
                shadows.push(shadow);
            }
        }
    }
    reader.texts.extend(shadows);
    Ok(PdfAudit {
        text: RemainingText {
            texts: reader.texts,
            holds_target,
            unchecked: check.unchecked.into_sorted_vec(),
            binary_files: reader.binary_files,
        },
        ..reader.audit.unwrap_or_default()
    })
}

impl Check<'_> {
    fn undrawn_stream(
        &mut self,
        overlay: &Overlay<'_, '_>,
        r: ObjRef,
        stream: &Stream,
        uses: &Uses,
    ) -> Result<()> {
        let dict = &stream.dict;
        self.object(r, &Object::Dict(dict.clone()));
        let is_walked =
            matches!(stream.data, Data::Source { offset, .. } if self.walked.contains(&offset));
        if is_walked || uses.programs.contains(&r) {
            return Ok(());
        }
        let Some((data, codec)) = skip_damage(overlay.decode_to_codec(stream))? else {
            self.unchecked.insert(r);
            return Ok(());
        };
        if !codec.is_empty() {
            self.data(r, &data, &codec, false);
            self.image(r, &data, &codec);
            return Ok(());
        }
        let glyph = uses.glyphs.get(&r);
        if glyph.is_some() || is_content(dict) {
            let own = overlay.dict(dict.get(b"Resources"))?;
            let resources = own.or_else(|| glyph.cloned()).unwrap_or_default();
            return self.alone(overlay, r, &data, &resources);
        }
        let holds_numbers = dict.has_name(b"Subtype", b"Image")
            || dict.get(b"ShadingType").is_some()
            || dict.get_int(b"FunctionType") == Some(0);
        if holds_numbers {
            return Ok(());
        }
        let is_map = uses.maps.contains(&r);
        let texts = if uses.is_packet(r, dict, &data) {
            let texts = packet::texts(&data, overlay.limits())?;
            if let Some(reader) = &mut self.reader
                && let Some(audit) = &mut reader.audit
                && !uses.files.contains(&r)
            {
                audit.packets.push((r, data));
            }
            texts
        } else {
            self.data(r, &data, &codec, is_map);
            if is_map {
                cmap_text::texts(&data)
            } else {
                let Some(found) = plain::read(&data) else {
                    self.unchecked.insert(r);
                    return Ok(());
                };
                if let Some(reader) = &mut self.reader
                    && !found.is_whole
                    && uses.files.contains(&r)
                {
                    reader.binary_files.push(r);
                }
                found.texts
            }
        };
        if let Some(reader) = &mut self.reader {
            reader.texts.extend(texts);
        }
        Ok(())
    }

    pub(super) fn image(&mut self, r: ObjRef, data: &[u8], codec: &Codec) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        let Some(format) = image::format(codec) else {
            return;
        };
        match format.texts(data) {
            Some(texts) => reader.texts.extend(texts),
            None => {
                self.unchecked.insert(r);
            }
        }
        if let Some(audit) = &mut reader.audit
            && format == image::Format::Jpeg
        {
            audit.jpegs.push((r, data.to_vec()));
        }
    }
}
