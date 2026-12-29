use crate::map::CosSet;

use super::Check;
use crate::content::{Item, Unused};
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::object::{Dict, Name, ObjRef, Object};
use crate::overlay::{Data, Node, Overlay, Stream};
use crate::redact::names::{Names, is_shown_text};
use crate::redact::pattern::{self, Pattern};
use crate::redact::uses::{Uses, is_content};
use crate::redact::{RedactTarget, cmap_text, image, markup, packet, plain, walk};
use crate::sort::sorted_by;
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
    /// Visible glyph occurrences whose text could not be recovered.
    pub unmapped_glyphs: usize,
    /// Fonts responsible for those occurrences.
    pub unmapped_fonts: usize,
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
    counted_names: CosSet<Name>,
    texts: Vec<String>,
    match_count: Option<usize>,
    holds_target: bool,
    binary_files: Vec<ObjRef>,
    audit: Option<PdfAudit>,
}

impl Reader<'_> {
    fn is_counting(&self) -> bool {
        self.match_count.is_some()
    }

    fn add_matches(&mut self, count: usize) {
        if let Some(total) = &mut self.match_count {
            *total += count;
        }
    }

    pub(super) fn glyphs(&mut self, glyphs: &[walk::Glyph]) {
        if self.is_counting() {
            let count = count_glyph_matches(self.names.patterns, glyphs);
            self.add_matches(count);
        } else {
            self.texts.push(walk::joined(glyphs));
        }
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
            if self.is_counting() {
                let texts = plain::read(unused)?.texts;
                let count = count_plain_texts(self.names.patterns, &texts, unused);
                self.add_matches(count);
            } else {
                let mut patterns = self.names.patterns.iter();
                self.holds_target |= patterns.any(|one| pattern::in_bytes(one, unused));
                self.texts.extend(plain::read(unused)?.texts);
            }
        }
        Some(())
    }

    pub(super) fn object(&mut self, object: &Object) {
        match object {
            Object::Name(name) => {
                if self.is_counting() {
                    if self.names.remains(name) {
                        self.counted_names.insert(name.clone());
                    }
                } else {
                    self.holds_target |= self.names.remains(name);
                    self.name_texts.extend(self.names.changeable_text(name));
                }
            }
            Object::String(string) => {
                let text = text::decode(&string.bytes);
                if self.is_counting() {
                    let mut count = pattern::count_in_string(self.names.patterns, &text);
                    if count == 0
                        && self
                            .names
                            .patterns
                            .iter()
                            .any(|one| pattern::in_bytes(one, &string.bytes))
                    {
                        count = 1;
                    }
                    self.add_matches(count);
                } else {
                    let mut patterns = self.names.patterns.iter();
                    self.holds_target |= patterns.any(|one| pattern::in_bytes(one, &string.bytes));
                    // A string can be a rich text (ISO 32000-1, 12.7.3.4).
                    self.texts.extend(markup::shown_in_string(&text));
                }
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

fn count_plain_texts(patterns: &[Pattern], texts: &[String], raw: &[u8]) -> usize {
    let count: usize = texts
        .iter()
        .map(|text| pattern::count_in_text(patterns, text))
        .sum();
    if count == 0 && patterns.iter().any(|one| pattern::in_bytes(one, raw)) {
        1
    } else {
        count
    }
}

fn count_glyph_matches(patterns: &[Pattern], glyphs: &[walk::Glyph]) -> usize {
    if patterns.is_empty() || glyphs.is_empty() {
        return 0;
    }
    let stream_order: Vec<usize> = (0..glyphs.len()).collect();
    let order = walk::reading_order(glyphs);
    let mut read_pos = vec![0usize; glyphs.len()];
    for (pos, &glyph_idx) in order.iter().enumerate() {
        read_pos[glyph_idx] = pos;
    }
    let mut candidates: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut push_matches = |glyph_order: &[usize]| {
        let texts: Vec<&str> = glyph_order
            .iter()
            .map(|&at| glyphs[at].text.as_str())
            .collect();
        let mut ranges = pattern::find(patterns, &texts);
        let skip = walk::line_end_hyphens(glyphs, glyph_order);
        if skip.iter().any(|&flag| flag) {
            ranges.extend(pattern::find_skipping(patterns, &texts, &skip));
        }
        for range in ranges {
            let indices = sorted_by(glyph_order[range].to_vec(), |&a, &b| {
                read_pos[a].cmp(&read_pos[b])
            });
            let mut deduped = Vec::with_capacity(indices.len());
            for g in indices {
                if deduped.last() != Some(&g) {
                    deduped.push(g);
                }
            }
            if let Some(&first_glyph) = deduped.first() {
                candidates.push((read_pos[first_glyph], deduped.len(), deduped));
            }
        }
    };
    push_matches(&stream_order);
    push_matches(&order);
    let candidates = sorted_by(candidates, |a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut claimed = vec![false; glyphs.len()];
    let mut count = 0;
    for (_, _, indices) in candidates {
        if indices.iter().all(|&g| !claimed[g]) {
            for g in indices {
                claimed[g] = true;
            }
            count += 1;
        }
    }
    count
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

#[doc(hidden)]
pub fn count_text_matches(doc: &CosDoc<'_>, targets: &[RedactTarget]) -> Result<usize> {
    let patterns = compile_text_patterns(targets)?;
    if patterns.is_empty() {
        return Ok(0);
    }
    let overlay = Overlay::new(doc);
    let mut names = Names::new(&patterns, doc.limits());
    let reachable = names.read(&overlay)?;
    let uses = Uses::read(&overlay, &reachable)?;
    let mut check = Check {
        reader: Some(Reader {
            names,
            name_texts: CosSet::new(),
            counted_names: CosSet::new(),
            texts: Vec::new(),
            match_count: Some(0),
            holds_target: false,
            binary_files: Vec::new(),
            audit: None,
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
    let Some(reader) = check.reader else {
        return Ok(0);
    };
    let mut total = reader.match_count.unwrap_or(0);
    for name in reader.counted_names.into_sorted_vec() {
        total += pattern::count_in_text(&patterns, &pattern::name_text(&name)).max(1);
    }
    Ok(total)
}

fn compile_text_patterns(targets: &[RedactTarget]) -> Result<Vec<Pattern>> {
    let mut patterns = Vec::new();
    for target in targets {
        if let RedactTarget::Text { text, ignore_case } = target {
            patterns.push(Pattern::new(text, *ignore_case).ok_or(CosError::Invalid(
                "a text target has no character other than whitespace",
            ))?);
        }
    }
    Ok(patterns)
}

fn read(doc: &CosDoc<'_>, targets: &[RedactTarget], audit: Option<PdfAudit>) -> Result<PdfAudit> {
    let patterns = compile_text_patterns(targets)?;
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
            counted_names: CosSet::new(),
            texts: Vec::new(),
            match_count: None,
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
        unmapped_glyphs: check.unmapped_glyphs,
        unmapped_fonts: check.unmapped_fonts.len(),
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
        if self.reader.as_ref().is_some_and(Reader::is_counting) {
            return self.count_undrawn_stream(overlay, r, dict, &data, uses, is_map);
        }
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

    fn count_undrawn_stream(
        &mut self,
        overlay: &Overlay<'_, '_>,
        r: ObjRef,
        dict: &Dict,
        data: &[u8],
        uses: &Uses,
        is_map: bool,
    ) -> Result<()> {
        let patterns = self.reader.as_ref().map_or(&[][..], |r| r.names.patterns);
        let count = if uses.is_packet(r, dict, data) {
            packet::count_matches(patterns, data, overlay.limits())?
        } else if is_map {
            cmap_text::texts(data)
                .iter()
                .map(|text| pattern::count_in_text(patterns, text))
                .sum()
        } else {
            let Some(found) = plain::read(data) else {
                self.unchecked.insert(r);
                return Ok(());
            };
            count_plain_texts(patterns, &found.texts, data)
        };
        if let Some(reader) = &mut self.reader {
            reader.add_matches(count);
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
            Some(texts) if reader.is_counting() => {
                let count: usize = texts
                    .iter()
                    .map(|text| pattern::count_in_text(reader.names.patterns, text))
                    .sum();
                reader.add_matches(count);
            }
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
