//! The check that a file holds no text of a list, in any revision, object,
//! stream or page.

use std::collections::BTreeSet;

use weavon_core::byte_source::ByteSource;

use crate::content;
use crate::cursor::read_range;
use crate::doc::CosDoc;
use crate::encoding::BaseEncoding;
use crate::error::{CosError, Result, skip_damage};
use crate::geometry::Matrix;
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Indirect, ObjRef, Object, StreamRef};
use crate::objstm::ObjStm;
use crate::overlay::Overlay;
use crate::page_edit::content_refs;
use crate::redact::IMAGE_FILTERS;
use crate::redact::pattern::{self, Pattern};
use crate::redact::walk::{Fonts, Glyph, Mark, reading_order, walk};
use crate::repair;
use crate::text;

/// The result of [`verify_redaction`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RedactionReport {
    /// `true` when the check found no text of the list and decoded each
    /// stream that it had to read.
    pub clean: bool,
    /// Each place that holds a text of the list.
    pub leaks: Vec<RedactionLeak>,
    /// The streams that are not image data and that the check cannot
    /// decode, so a text of the list can hide in them.
    pub unchecked: Vec<ObjRef>,
}

/// One place that holds a text of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RedactionLeak {
    /// The index of the text in the list.
    pub pattern: usize,
    /// Where the text is.
    pub place: LeakPlace,
}

/// Where [`verify_redaction`] found a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum LeakPlace {
    /// The bytes of the file at this offset, as UTF-8, PDFDocEncoding,
    /// UTF-16BE or hexadecimal digits.
    Bytes {
        /// The offset of the first byte.
        offset: u64,
    },
    /// A string of an object, in any revision or object stream.
    Object(ObjRef),
    /// The decoded data of a stream, in any revision.
    Stream(ObjRef),
    /// The text that a page shows, with its forms and its annotations.
    PageText {
        /// The 1-based number of the page.
        page: usize,
    },
}

const CHUNK: usize = 1 << 20;

/// Looks for each text of `patterns` in the file of `source`, in any case.
///
/// The check reads the bytes of the file, the strings of each object of
/// each revision and of each object stream, the decoded data of each
/// stream, and the text of each page with its form XObjects and its
/// annotation appearances. A match of a text in a string or in the text
/// of a page skips whitespace. A pattern that is also PDF syntax, such as
/// `Page`, matches the syntax.
///
/// # Errors
///
/// [`CosError::Invalid`] for a pattern with no character other than
/// whitespace, the errors of [`CosDoc::open`], and
/// [`CosError::Cancelled`] or [`CosError::Timeout`] from the limits.
pub fn verify_redaction(
    source: &dyn ByteSource,
    patterns: &[&str],
    limits: CosLimits,
) -> Result<RedactionReport> {
    let compiled: Vec<Pattern> = patterns
        .iter()
        .map(|text| Pattern::new(text, true))
        .collect::<Option<_>>()
        .ok_or(CosError::Invalid(
            "a pattern has no character other than whitespace",
        ))?;
    let needles: Vec<Vec<Vec<u8>>> = patterns.iter().map(|text| needles(text)).collect();
    let mut check = Check {
        patterns: &compiled,
        leaks: BTreeSet::new(),
        unchecked: BTreeSet::new(),
    };
    check.bytes(source, &needles, &limits)?;
    let doc = CosDoc::open(source, limits)?;
    let mut headers = Vec::new();
    repair::headers(source, doc.limits(), |r, offset| {
        if headers.len() >= doc.limits().max_objects as usize {
            return Err(CosError::Limit(Limit::Objects));
        }
        headers.push((r, offset));
        Ok(())
    })?;
    for (_, offset) in headers {
        let Some((r, found)) = skip_damage(doc.object_at(offset))? else {
            continue;
        };
        match found {
            Indirect::Object(object) => check.object(r, &object),
            Indirect::Stream(stream) => check.stream(&doc, r, &stream)?,
        }
    }
    check.pages(&doc)?;
    let leaks: Vec<RedactionLeak> = check.leaks.into_iter().collect();
    let unchecked: Vec<ObjRef> = check.unchecked.into_iter().collect();
    Ok(RedactionReport {
        clean: leaks.is_empty() && unchecked.is_empty(),
        leaks,
        unchecked,
    })
}

/// Returns the byte forms of a pattern in lowercase: UTF-8,
/// PDFDocEncoding, UTF-16BE, and the hexadecimal digits of each.
fn needles(text: &str) -> Vec<Vec<u8>> {
    let mut forms = BTreeSet::new();
    for case in [text.to_owned(), text.to_lowercase(), text.to_uppercase()] {
        let utf8 = case.as_bytes().to_vec();
        let pdf_doc: Option<Vec<u8>> = case
            .chars()
            .map(|c| BaseEncoding::PdfDoc.encode(c))
            .collect();
        let utf16: Vec<u8> = case.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for form in [Some(utf8), pdf_doc, Some(utf16)].into_iter().flatten() {
            let hex: Vec<u8> = form
                .iter()
                .flat_map(|byte| format!("{byte:02x}").into_bytes())
                .collect();
            forms.insert(hex);
            forms.insert(form);
        }
    }
    forms
        .into_iter()
        .map(|form| form.to_ascii_lowercase())
        .collect()
}

struct Check<'p> {
    patterns: &'p [Pattern],
    leaks: BTreeSet<RedactionLeak>,
    unchecked: BTreeSet<ObjRef>,
}

impl Check<'_> {
    fn leak(&mut self, pattern: usize, place: LeakPlace) {
        self.leaks.insert(RedactionLeak { pattern, place });
    }

    /// Looks for each needle in the bytes of the file, with an overlap
    /// between the chunks.
    fn bytes(
        &mut self,
        source: &dyn ByteSource,
        needles: &[Vec<Vec<u8>>],
        limits: &CosLimits,
    ) -> Result<()> {
        let longest = needles.iter().flatten().map(Vec::len).max().unwrap_or(1);
        let mut at = 0u64;
        let mut window: Vec<u8> = Vec::new();
        let mut base = 0u64;
        while at < source.len() {
            limits.check()?;
            let chunk = read_range(source, at, CHUNK)?;
            if chunk.is_empty() {
                break;
            }
            at += chunk.len() as u64;
            window.extend(chunk.iter().map(u8::to_ascii_lowercase));
            for (pattern, forms) in needles.iter().enumerate() {
                for needle in forms {
                    for found in find_all(&window, needle) {
                        self.leak(
                            pattern,
                            LeakPlace::Bytes {
                                offset: base + found as u64,
                            },
                        );
                    }
                }
            }
            let keep = window.len().min(longest.saturating_sub(1));
            base += (window.len() - keep) as u64;
            window.drain(..window.len() - keep);
        }
        Ok(())
    }

    fn object(&mut self, r: ObjRef, object: &Object) {
        for (index, pattern) in self.patterns.iter().enumerate() {
            if holds_string(pattern, object) {
                self.leak(index, LeakPlace::Object(r));
            }
        }
    }

    fn stream(&mut self, doc: &CosDoc<'_>, r: ObjRef, stream: &StreamRef) -> Result<()> {
        self.object(r, &Object::Dict(stream.dict.clone()));
        let data = match doc.decode_stream(stream) {
            Ok(data) => data,
            Err(error @ (CosError::Cancelled | CosError::Timeout | CosError::Io(_))) => {
                return Err(error);
            }
            Err(_) => {
                if !is_image(&stream.dict) {
                    self.unchecked.insert(r);
                }
                return Ok(());
            }
        };
        for (index, pattern) in self.patterns.iter().enumerate() {
            if pattern::holds(pattern, &data) {
                self.leak(index, LeakPlace::Stream(r));
            }
        }
        if stream.dict.has_name(b"Type", b"ObjStm") {
            let Some(objstm) = skip_damage(ObjStm::parse(
                data,
                &stream.dict,
                stream.data_offset,
                doc.limits(),
            ))?
            else {
                return Ok(());
            };
            for (index, (num, _)) in (0u32..).zip(&objstm.objects) {
                if let Some(object) = skip_damage(objstm.get(*num, index, doc.limits()))? {
                    self.object(ObjRef::new(*num, 0), &object);
                }
            }
        }
        Ok(())
    }

    /// Looks for each pattern in the text of each page, in the order of the
    /// content and in reading order.
    fn pages(&mut self, doc: &CosDoc<'_>) -> Result<()> {
        let overlay = Overlay::new(doc);
        let mut fonts = Fonts::default();
        for (index, page) in doc.pages()?.iter().enumerate() {
            let resources = overlay.dict(page.get(b"Resources"))?.unwrap_or_default();
            let mut data = Vec::new();
            for r in content_refs(&overlay, page.dict.get(b"Contents"))? {
                let stream = overlay.stream(Some(&Object::Ref(r)))?;
                match stream
                    .map(|(_, stream)| skip_damage(overlay.decode(&stream)))
                    .transpose()?
                    .flatten()
                {
                    Some(part) => data.extend(part),
                    None => {
                        self.unchecked.insert(r);
                    }
                }
                data.push(b'\n');
            }
            let shown = self.glyphs(
                &overlay,
                &data,
                &resources,
                Matrix::IDENTITY,
                &mut fonts,
                &mut Vec::new(),
            )?;
            self.page_text(index + 1, &shown);
            for annot in overlay.array(page.dict.get(b"Annots"))?.unwrap_or_default() {
                let dict = overlay.dict(Some(&annot))?.unwrap_or_default();
                for (_, value) in overlay.dict(dict.get(b"AP"))?.unwrap_or_default().iter() {
                    let mut streams = Vec::new();
                    match overlay.stream(Some(value))? {
                        Some(found) => streams.push(found),
                        None => {
                            for (_, state) in overlay.dict(Some(value))?.unwrap_or_default().iter()
                            {
                                streams.extend(overlay.stream(Some(state))?);
                            }
                        }
                    }
                    for (r, stream) in streams {
                        let Some(data) = skip_damage(overlay.decode(&stream))? else {
                            self.unchecked.insert(r);
                            continue;
                        };
                        let resources = overlay
                            .dict(stream.dict.get(b"Resources"))?
                            .unwrap_or_default();
                        let shown = self.glyphs(
                            &overlay,
                            &data,
                            &resources,
                            Matrix::IDENTITY,
                            &mut fonts,
                            &mut vec![r],
                        )?;
                        self.page_text(index + 1, &shown);
                    }
                }
            }
        }
        Ok(())
    }

    fn page_text(&mut self, page: usize, glyphs: &[Glyph]) {
        let order = reading_order(glyphs);
        for (index, pattern) in self.patterns.iter().enumerate() {
            let one = std::slice::from_ref(pattern);
            let in_order =
                !pattern::find(one, glyphs.iter().map(|glyph| glyph.text.as_str())).is_empty();
            let read =
                !pattern::find(one, order.iter().map(|&at| glyphs[at].text.as_str())).is_empty();
            if in_order || read {
                self.leak(index, LeakPlace::PageText { page });
            }
        }
    }

    /// Returns the glyphs of a content stream, with the glyphs of each form
    /// XObject at the place of its `Do`.
    fn glyphs(
        &mut self,
        overlay: &Overlay<'_, '_>,
        data: &[u8],
        resources: &Dict,
        ctm: Matrix,
        fonts: &mut Fonts,
        stack: &mut Vec<ObjRef>,
    ) -> Result<Vec<Glyph>> {
        let Some(items) = skip_damage(content::parse(data, overlay.limits()))? else {
            return Ok(Vec::new());
        };
        let found = walk(overlay, &items, resources, ctm, fonts)?;
        let mut out = Vec::with_capacity(found.glyphs.len());
        let mut glyphs = found.glyphs.into_iter().peekable();
        for (&index, mark) in &found.marks {
            let Mark::Form { r, ctm, .. } = mark else {
                continue;
            };
            while glyphs.peek().is_some_and(|glyph| glyph.item < index) {
                out.extend(glyphs.next());
            }
            if stack.contains(r) || stack.len() >= overlay.limits().max_depth {
                continue;
            }
            let Some((_, stream)) = overlay.stream(Some(&Object::Ref(*r)))? else {
                continue;
            };
            let Some(form) = skip_damage(overlay.decode(&stream))? else {
                self.unchecked.insert(*r);
                continue;
            };
            let own = overlay
                .dict(stream.dict.get(b"Resources"))?
                .unwrap_or_else(|| resources.clone());
            stack.push(*r);
            out.extend(self.glyphs(overlay, &form, &own, *ctm, fonts, stack)?);
            stack.pop();
        }
        out.extend(glyphs);
        Ok(out)
    }
}

fn is_image(dict: &Dict) -> bool {
    let filters = match dict.get(b"Filter") {
        Some(Object::Name(name)) => vec![name.clone()],
        Some(Object::Array(items)) => items.iter().filter_map(Object::as_name).cloned().collect(),
        _ => Vec::new(),
    };
    filters
        .iter()
        .any(|filter| IMAGE_FILTERS.contains(&filter.as_bytes()))
}

fn holds_string(pattern: &Pattern, object: &Object) -> bool {
    match object {
        Object::String(string) => {
            pattern::contains(pattern, &text::decode(&string.bytes))
                || pattern::holds(pattern, &string.bytes)
        }
        Object::Array(items) => items.iter().any(|item| holds_string(pattern, item)),
        Object::Dict(dict) => dict.iter().any(|(_, value)| holds_string(pattern, value)),
        _ => false,
    }
}

fn find_all<'h>(haystack: &'h [u8], needle: &'h [u8]) -> impl Iterator<Item = usize> + 'h {
    let first = needle.first().copied();
    (0..haystack
        .len()
        .saturating_sub(needle.len().saturating_sub(1)))
        .filter(move |&at| Some(haystack[at]) == first && haystack[at..].starts_with(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_needles_hold_each_encoding_and_case() {
        let forms = needles("Jo");
        for form in [&b"jo"[..], b"\x00j\x00o", b"4a6f", b"6a6f", b"004a006f"] {
            assert!(
                forms.iter().any(|needle| needle == form),
                "{:?}",
                String::from_utf8_lossy(form)
            );
        }
        assert_eq!(find_all(b"xjojo", b"jo").collect::<Vec<_>>(), [1, 3]);
    }
}
