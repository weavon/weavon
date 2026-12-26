mod remaining;

use std::ops::Range;
use std::rc::Rc;

use weavon_core::byte_source::ByteSource;

use crate::content::{self, Item, Unused};
use crate::cursor::read_range;
use crate::doc::CosDoc;
use crate::encoding::BaseEncoding;
use crate::error::{CosError, Result, skip_damage};
use crate::geometry::{Bounds, Matrix};
use crate::limits::{CosLimits, FormWork, Limit};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Indirect, Name, ObjRef, Object, StreamRef};
use crate::objstm::ObjStm;
use crate::overlay::{Data, Overlay, Stream, collect_refs};
use crate::page_edit::{content_refs, join_content};
use crate::pages::Page;
use crate::redact::names::is_shown_text;
use crate::redact::pattern::{self, Pattern};
use crate::redact::walk::{
    Fonts, Glyph, Mark, TileSpan, TilingPattern, extracted_text, joined, line_end_hyphens,
    reading_order, walk,
};
use crate::redact::{RedactTarget, Uses, cmap_text, font_file, image, inline_image, readable};
use crate::repair;
use crate::stream::Codec;
use crate::text;
use crate::xref::XrefEntry;

pub use remaining::{PdfAudit, RemainingText, audit_text, remaining_text};

/// The result of [`verify_redaction`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RedactionReport {
    /// `true` when the check found no target of the list and read each
    /// object and stream that it had to read. A region checks page geometry.
    /// Only a text target triggers a search across all revisions.
    pub clean: bool,
    /// Each place that holds a target of the list. For each text, the
    /// list keeps a fixed number of [`LeakPlace::Bytes`] places, the first
    /// in the file.
    pub leaks: Vec<RedactionLeak>,
    /// The objects that the check cannot read, so a target of the list
    /// can hide in them. These are objects that do not parse, streams that
    /// the check cannot decode, content that does not parse, and form
    /// XObjects past [`CosLimits::max_depth`](crate::CosLimits::max_depth).
    /// A stream with a reference in its `/Filter` or `/DecodeParms` is also
    /// here when it is of an earlier revision. A stream with such a
    /// reference, or with a reference as its `/Length`, is also here when
    /// the newest trailer does not reach it. Content that shows text is
    /// also here when the newest trailer does not reach it and no revision
    /// draws it, because the check cannot find its fonts. The catalog of an
    /// earlier revision is here when its page tree does not parse.
    pub unchecked: Vec<ObjRef>,
    /// `true` when a page shows text. The space of a removed text can keep
    /// its width, and the check does not look for such a space.
    pub shows_text: bool,
    /// `true` when a page draws an image. The check does not read the text
    /// that the pixels of an image show.
    pub draws_images: bool,
}

/// One place that holds a target of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RedactionLeak {
    /// The index of the target in the list.
    pub target: usize,
    /// Where the target is.
    pub place: LeakPlace,
}

/// Where [`verify_redaction`] found a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum LeakPlace {
    /// The bytes of the file at this offset, as UTF-8, PDFDocEncoding,
    /// UTF-16 or hexadecimal digits.
    Bytes {
        /// The offset of the first byte.
        offset: u64,
    },
    /// A string or a name of an object, in any revision or object stream.
    /// The trailer counts as a part of the catalog.
    Object(ObjRef),
    /// The decoded data of a stream, in any revision, or the text that the
    /// stream shows on a page of an earlier revision, in a tiling pattern
    /// or in a soft mask.
    Stream(ObjRef),
    /// The text that a page of the newest revision shows, with its forms
    /// and its annotations.
    PageText {
        /// The 1-based number of the page.
        page: usize,
    },
    /// The area of a [`RedactTarget::Region`]: a glyph, an image, a
    /// shading or an annotation of the page that the rectangle overlaps.
    Area {
        /// The 1-based number of the page.
        page: usize,
    },
}

const CHUNK: usize = 1 << 20;

const MAX_OFFSETS: usize = 32;

/// Looks for each target of `targets` in the file of `source`.
///
/// For a text target, the check reads the bytes of the file, the strings
/// and the names of each object of each revision and of each object stream,
/// the decoded data of each stream, and the text of each page of each
/// revision with its form XObjects and its annotation appearances. It finds
/// the text in any case, also when the target does not ignore the case. A
/// match of a text in a string or in the text of a page skips whitespace. A
/// pattern that is also PDF syntax, such as `Page`, matches the syntax. A
/// pattern with whitespace, such as `Media Box`, does not match the name
/// `/MediaBox`.
///
/// In an image, the check reads the data that the filters before the image
/// codec give. In a JPEG image, it reads the application and comment
/// segments and the data after the image. In a character map, it ignores
/// the words of the syntax. In a font file, it ignores the table directory.
///
/// For a region target, the check reads the content of the page with its
/// form XObjects, and finds each glyph, image, shading and annotation that
/// the rectangle overlaps, as [`redact_pdf`](crate::redact_pdf) does. A
/// glyph that a clip hides counts, and so does a glyph with no finite box.
/// The check does not take paths. It takes the glyphs of a
/// [`RedactOptions::label`](crate::RedactOptions::label).
///
/// # Errors
///
/// [`CosError::Invalid`] for a text target with no character other than
/// whitespace and for a region on a page that the document does not have,
/// [`CosError::Limit`] when the file has more object headers than
/// [`CosLimits::max_objects`] or when the content streams of a page pass
/// [`CosLimits::max_decoded_len`] together, the errors of
/// [`CosDoc::open`], and [`CosError::Cancelled`] or [`CosError::Timeout`]
/// from the limits.
pub fn verify_redaction(
    source: &dyn ByteSource,
    targets: &[RedactTarget],
    limits: CosLimits,
) -> Result<RedactionReport> {
    let mut compiled = Vec::new();
    let mut texts = Vec::new();
    let mut forms = Vec::new();
    let mut areas: CosMap<usize, Vec<(usize, Bounds)>> = CosMap::new();
    for (index, target) in targets.iter().enumerate() {
        match target {
            RedactTarget::Text { text, .. } => {
                compiled.push(Pattern::new(text, true).ok_or(CosError::Invalid(
                    "a text target has no character other than whitespace",
                ))?);
                forms.push(needles(text));
                texts.push(index);
            }
            RedactTarget::Region { page, rect } => {
                areas
                    .get_or_default(*page)
                    .push((index, Bounds::of_rect(*rect)));
            }
        }
    }
    let mut check = Check {
        patterns: &compiled,
        texts,
        areas,
        ..Check::default()
    };
    let doc = CosDoc::open(source, limits)?;
    check.pages(&doc)?;
    if !compiled.is_empty() {
        check.earlier_pages(&doc)?;
        check.bytes(source, &forms, doc.limits())?;
        let mut headers = Vec::new();
        repair::headers_and_trailer(source, doc.limits(), |r, offset| {
            if headers.len() >= doc.limits().max_objects as usize {
                return Err(CosError::Limit(Limit::Objects));
            }
            headers.push((r, offset));
            Ok(())
        })?;
        for revision in doc.revisions() {
            let r = revision
                .trailer
                .get_ref(b"Root")
                .unwrap_or(ObjRef::new(0, 0));
            check.object(r, &Object::Dict(revision.trailer.clone()));
        }
        let mut current_end = 0;
        for (r, offset) in headers {
            let attached = offset < current_end;
            match skip_damage(doc.object_at(offset))? {
                Some((r, Indirect::Object(object))) => check.object(r, &object),
                Some((r, Indirect::Stream(stream))) => {
                    if doc.is_current(r, offset) {
                        current_end = current_end.max(stream.data_offset + stream.data_len);
                    }
                    check.stream(&doc, r, offset, &stream, attached)?;
                }
                None => {
                    check.unchecked.insert(r);
                }
            }
        }
    }
    let leaks: Vec<RedactionLeak> = check.leaks.into_sorted_vec();
    let unchecked: Vec<ObjRef> = check.unchecked.into_sorted_vec();
    Ok(RedactionReport {
        clean: leaks.is_empty() && unchecked.is_empty(),
        leaks,
        unchecked,
        shows_text: check.shows_text,
        draws_images: check.draws_images,
    })
}

fn needles(text: &str) -> Vec<Vec<u8>> {
    let mut forms = CosSet::new();
    for case in [text.to_owned(), text.to_lowercase(), text.to_uppercase()] {
        let utf8 = case.as_bytes().to_vec();
        let pdf_doc: Option<Vec<u8>> = case
            .chars()
            .map(|c| BaseEncoding::PdfDoc.encode(c))
            .collect();
        let big = case.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let little = case.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let all = [Some(utf8), pdf_doc, Some(big), Some(little)];
        for form in all.into_iter().flatten() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let mut hex = Vec::with_capacity(form.len() * 2);
            for &byte in &form {
                hex.push(HEX[(byte >> 4) as usize]);
                hex.push(HEX[(byte & 0x0F) as usize]);
            }
            forms.insert(hex);
            forms.insert(form);
        }
    }
    forms
        .into_sorted_vec()
        .into_iter()
        .map(|form| form.to_ascii_lowercase())
        .collect()
}

#[derive(Default)]
struct Shown {
    glyphs: Vec<Glyph>,
    actual_spans: Vec<(Range<usize>, String)>,
    painted: Vec<Bounds>,
}

#[derive(Default)]
struct Check<'p> {
    patterns: &'p [Pattern],
    reader: Option<remaining::Reader<'p>>,
    texts: Vec<usize>,
    areas: CosMap<usize, Vec<(usize, Bounds)>>,
    leaks: CosSet<RedactionLeak>,
    unchecked: CosSet<ObjRef>,
    reachable: Option<CosSet<ObjRef>>,
    uses: Uses,
    fonts: Fonts,
    page: usize,
    earlier: bool,
    newest: CosMap<ObjRef, Option<Object>>,
    walked: CosSet<u64>,
    work: FormWork,
    forms: CosMap<ObjRef, Option<Form>>,
    shows_text: bool,
    draws_images: bool,
}

type Form = (Rc<[u8]>, Option<Dict>);

impl Check<'_> {
    fn leak(&mut self, pattern: usize, place: LeakPlace) -> bool {
        let target = self.texts[pattern];
        self.leaks.insert(RedactionLeak { target, place })
    }

    fn bytes(
        &mut self,
        source: &dyn ByteSource,
        needles: &[Vec<Vec<u8>>],
        limits: &CosLimits,
    ) -> Result<()> {
        let longest = needles.iter().flatten().map(Vec::len).max().unwrap_or(1);
        let mut offsets = vec![0; needles.len()];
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
                        if offsets[pattern] == MAX_OFFSETS {
                            break;
                        }
                        let place = LeakPlace::Bytes {
                            offset: base + found as u64,
                        };
                        if self.leak(pattern, place) {
                            offsets[pattern] += 1;
                        }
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
        if let Some(reader) = &mut self.reader {
            return reader.object(object);
        }
        for (index, pattern) in self.patterns.iter().enumerate() {
            if holds_text(pattern, object) {
                self.leak(index, LeakPlace::Object(r));
            }
        }
    }

    fn stream(
        &mut self,
        doc: &CosDoc<'_>,
        r: ObjRef,
        offset: u64,
        stream: &StreamRef,
        attached: bool,
    ) -> Result<()> {
        self.object(r, &Object::Dict(stream.dict.clone()));
        let mut refs = Vec::new();
        for key in [&b"Filter"[..], b"DecodeParms"] {
            if let Some(value) = stream.dict.get(key) {
                collect_refs(value, &mut refs);
            }
        }
        let current = doc.is_current(r, offset);
        let length = current && matches!(stream.dict.get(b"Length"), Some(Object::Ref(_)));
        let live = current && self.reachable(doc)?.contains(&r);
        if (!refs.is_empty() || length) && !live {
            self.unchecked.insert(r);
            return Ok(());
        }
        let program = live && self.uses.programs.contains(&r);
        let is_map = live && self.uses.maps.contains(&r);
        let Some((data, codec)) = readable(doc.decode_to_codec(stream))? else {
            self.unchecked.insert(r);
            return Ok(());
        };
        let text = match program {
            true => font_file::searchable(&data),
            false => &data,
        };
        self.data(r, text, &codec, is_map);
        if codec.is_empty()
            && !program
            && !attached
            && !self.walked.contains(&stream.data_offset)
            && content::shows_text(&data, doc.limits())?
        {
            let overlay = Overlay::new(doc);
            match overlay.dict(stream.dict.get(b"Resources"))? {
                Some(resources) if live => self.alone(&overlay, r, &data, &resources)?,
                _ if !live || stream.dict.has_name(b"Subtype", b"Form") => {
                    self.unchecked.insert(r);
                }
                _ => {}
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
                self.unchecked.insert(r);
                return Ok(());
            };
            for (index, (num, _)) in (0u32..).zip(&objstm.objects) {
                let r = ObjRef::new(*num, 0);
                match skip_damage(objstm.get(*num, index, doc.limits()))? {
                    Some(object) => self.object(r, &object),
                    None => {
                        self.unchecked.insert(r);
                    }
                }
            }
        }
        Ok(())
    }

    fn data(&mut self, r: ObjRef, data: &[u8], codec: &Codec, is_map: bool) {
        let format = image::format(codec);
        let holds = match is_map {
            true => cmap_text::holds,
            false => pattern::in_bytes,
        };
        for (index, pattern) in self.patterns.iter().enumerate() {
            if image::holds(data, format, &|data| holds(pattern, data)) {
                self.leak(index, LeakPlace::Stream(r));
            }
        }
    }

    fn reachable(&mut self, doc: &CosDoc<'_>) -> Result<&CosSet<ObjRef>> {
        if self.reachable.is_none() {
            let overlay = Overlay::new(doc);
            let found_vec = skip_damage(overlay.reachable())?.unwrap_or_default();
            self.uses = skip_damage(Uses::read(&overlay, &found_vec))?.unwrap_or_default();
            let mut found: CosSet<ObjRef> = found_vec.iter().copied().collect();
            for r in &found_vec {
                if let Some(XrefEntry::Compressed { stream, .. }) = doc.xref_entry(r.num) {
                    found.insert(ObjRef::new(stream, 0));
                }
            }
            self.reachable = Some(found);
        }
        Ok(self.reachable.get_or_insert_default())
    }

    fn pages(&mut self, doc: &CosDoc<'_>) -> Result<()> {
        let overlay = Overlay::new(doc);
        let pages = doc.pages()?;
        if self
            .areas
            .keys()
            .any(|page| !(1..=pages.len()).contains(page))
        {
            return Err(CosError::Invalid(
                "a region is on a page that the document does not have",
            ));
        }
        for (index, page) in pages.iter().enumerate() {
            self.page = index + 1;
            let areas = self.areas.remove(&self.page).unwrap_or_default();
            self.page_content(&overlay, page, &areas)?;
            self.newest
                .insert(page.r, page.inherited(b"Resources").cloned());
        }
        Ok(())
    }

    /// A reader can go back to an earlier revision (ISO 32000-1, 7.5.6), and
    /// a composite font hides the text from a search of the decoded data.
    fn earlier_pages(&mut self, doc: &CosDoc<'_>) -> Result<()> {
        self.earlier = true;
        let mut before = CosMap::new();
        doc.earlier_revisions(|old, changed| {
            let newest = |num: u32| doc.xref_entry(num) != old.xref_entry(num);
            let mut since_newest = Closure::new(old, &newest);
            let revised = |num: u32| changed.contains(&num);
            let mut since_before = Closure::new(old, &revised);
            self.fonts = Fonts::default();
            let mut pages = CosMap::new();
            let Some(tree) = skip_damage(old.pages())? else {
                // The first part of a linearized file has no catalog.
                if skip_damage(old.catalog())?.is_some() {
                    self.unchecked.extend(old.root());
                }
                return Ok(());
            };
            for page in tree {
                let inherited = page.inherited(b"Resources").cloned();
                let same = (self.newest.get(&page.r) == Some(&inherited)
                    && !since_newest.page_changed(&page)?)
                    || (before.get(&page.r) == Some(&inherited)
                        && !since_before.page_changed(&page)?);
                if !same {
                    skip_damage(self.page_content(&Overlay::new(old), &page, &[]))?;
                }
                pages.insert(page.r, inherited);
            }
            before = pages;
            Ok(())
        })?;
        self.fonts = Fonts::default();
        Ok(())
    }

    fn page_content(
        &mut self,
        overlay: &Overlay<'_, '_>,
        page: &Page,
        areas: &[(usize, Bounds)],
    ) -> Result<()> {
        self.work = FormWork::default();
        self.forms.clear();
        let resources = overlay.dict(page.get(b"Resources"))?.unwrap_or_default();
        let refs = content_refs(overlay, page.dict.get(b"Contents"))?;
        let mut data = Vec::new();
        for &r in &refs {
            let part = match overlay.stream(Some(&Object::Ref(r)))? {
                Some((_, stream)) => self.content(overlay, r, &stream)?,
                None => {
                    self.unchecked.insert(r);
                    None
                }
            };
            join_content(&mut data, &part.unwrap_or_default(), overlay.limits())?;
        }
        let shown = self.glyphs(
            overlay,
            &data,
            &refs,
            &resources,
            Matrix::IDENTITY,
            &mut Vec::new(),
            !areas.is_empty(),
        )?;
        self.page_text(&shown.glyphs, &shown.actual_spans, &refs);
        let glyphs = shown.glyphs.iter().map(|glyph| glyph.bounds);
        self.area_leaks(areas, shown.painted.iter().copied().chain(glyphs));
        for annot in overlay.array(page.dict.get(b"Annots"))?.unwrap_or_default() {
            let dict = overlay.dict(Some(&annot))?.unwrap_or_default();
            if let Some(rect) = overlay
                .array(dict.get(b"Rect"))?
                .and_then(|rect| Bounds::from_objects(&rect))
            {
                self.area_leaks(areas, [rect]);
            }
            for (_, value) in overlay.dict(dict.get(b"AP"))?.unwrap_or_default().iter() {
                let mut streams = Vec::new();
                match overlay.stream(Some(value))? {
                    Some(found) => streams.push(found),
                    None => {
                        for (_, state) in overlay.dict(Some(value))?.unwrap_or_default().iter() {
                            streams.extend(overlay.stream(Some(state))?);
                        }
                    }
                }
                for (r, stream) in streams {
                    let Some(data) = self.content(overlay, r, &stream)? else {
                        continue;
                    };
                    let resources = overlay
                        .dict(stream.dict.get(b"Resources"))?
                        .unwrap_or_default();
                    self.alone(overlay, r, &data, &resources)?;
                }
            }
        }
        Ok(())
    }

    fn alone(
        &mut self,
        overlay: &Overlay<'_, '_>,
        r: ObjRef,
        data: &[u8],
        resources: &Dict,
    ) -> Result<()> {
        self.work = FormWork::default();
        self.forms.clear();
        let stack = &mut vec![r];
        let shown = self.glyphs(
            overlay,
            data,
            &[r],
            resources,
            Matrix::IDENTITY,
            stack,
            false,
        )?;
        self.page_text(&shown.glyphs, &shown.actual_spans, &[r]);
        Ok(())
    }

    fn content(
        &mut self,
        overlay: &Overlay<'_, '_>,
        r: ObjRef,
        stream: &Stream,
    ) -> Result<Option<Vec<u8>>> {
        if let Data::Source { offset, .. } = stream.data {
            self.walked.insert(offset);
        }
        let data = skip_damage(overlay.decode(stream))?;
        if data.is_none() {
            self.unchecked.insert(r);
        }
        Ok(data)
    }

    /// The content and the own resources of a form, read one time for each
    /// page.
    fn form(&mut self, overlay: &Overlay<'_, '_>, r: ObjRef) -> Result<Option<Form>> {
        if let Some(form) = self.forms.get(&r) {
            return Ok(form.clone());
        }
        let mut form = None;
        if let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))?
            && let Some(data) = self.content(overlay, r, &stream)?
        {
            let own = overlay.dict(stream.dict.get(b"Resources"))?;
            form = Some((Rc::from(data), own));
        }
        self.forms.insert(r, form.clone());
        Ok(form)
    }

    fn shown_at(&self, owners: &[ObjRef]) -> LeakPlace {
        match owners.first() {
            Some(&r) if self.earlier => LeakPlace::Stream(r),
            _ => LeakPlace::PageText { page: self.page },
        }
    }

    fn area_leaks(&mut self, areas: &[(usize, Bounds)], marks: impl IntoIterator<Item = Bounds>) {
        let page = self.page;
        for bounds in marks {
            for &(target, area) in areas {
                if !bounds.is_finite() || area.overlaps(bounds) {
                    let place = LeakPlace::Area { page };
                    self.leaks.insert(RedactionLeak { target, place });
                }
            }
        }
    }

    fn page_text(
        &mut self,
        glyphs: &[Glyph],
        actual_spans: &[(Range<usize>, String)],
        owners: &[ObjRef],
    ) {
        if let Some(reader) = &mut self.reader {
            reader.glyphs(glyphs);
        }
        if self.patterns.is_empty() {
            return;
        }
        let place = self.shown_at(owners);
        let stream_order: Vec<usize> = (0..glyphs.len()).collect();
        let order = reading_order(glyphs);
        let in_order_texts: Vec<&str> = glyphs.iter().map(|glyph| glyph.text.as_str()).collect();
        let read_texts: Vec<&str> = order.iter().map(|&at| glyphs[at].text.as_str()).collect();
        let stream_skip = line_end_hyphens(glyphs, &stream_order);
        let read_skip = line_end_hyphens(glyphs, &order);
        let has_stream_skip = stream_skip.iter().any(|&skip| skip);
        let has_read_skip = read_skip.iter().any(|&skip| skip);
        let joined_stream = joined(glyphs);
        let extracted_stream = extracted_text(glyphs, actual_spans, &stream_order);
        let extracted_read = extracted_text(glyphs, actual_spans, &order);
        for (index, pattern) in self.patterns.iter().enumerate() {
            let one = std::slice::from_ref(pattern);
            let hit = !pattern::find(one, &in_order_texts).is_empty()
                || !pattern::find(one, &read_texts).is_empty()
                || (has_stream_skip
                    && !pattern::find_skipping(one, &in_order_texts, &stream_skip).is_empty())
                || (has_read_skip
                    && !pattern::find_skipping(one, &read_texts, &read_skip).is_empty())
                || pattern::contains(pattern, &joined_stream)
                || pattern::contains(pattern, &extracted_stream)
                || pattern::contains(pattern, &extracted_read);
            if hit {
                self.leak(index, place);
            }
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn glyphs(
        &mut self,
        overlay: &Overlay<'_, '_>,
        data: &[u8],
        owners: &[ObjRef],
        resources: &Dict,
        ctm: Matrix,
        stack: &mut Vec<ObjRef>,
        check_areas: bool,
    ) -> Result<Shown> {
        let Some((items, unused)) = skip_damage(content::parse_all(data, overlay.limits()))? else {
            self.unchecked.extend(owners.iter().copied());
            return Ok(Shown::default());
        };
        if !stack.is_empty() {
            overlay
                .limits()
                .run_forms(&mut self.work, items.len() as u64, 0)?;
        }
        self.operands(&items, &unused, data, owners);
        self.inline_images(&items, owners, overlay.doc())?;
        let found = walk(overlay, &items, resources, ctm, &mut self.fonts)?;
        self.shows_text |= !found.glyphs.is_empty();
        self.draws_images |= found
            .marks
            .iter()
            .any(|(_, mark)| matches!(mark, Mark::Image(_)));
        if !stack.is_empty() {
            overlay
                .limits()
                .run_forms(&mut self.work, 0, found.glyphs.len() as u64)?;
        }
        let mut painted: Vec<Bounds> = found
            .marks
            .iter()
            .filter_map(|(_, mark)| match mark {
                Mark::Image(bounds) | Mark::Shading { clip: bounds } => Some(*bounds),
                _ => None,
            })
            .collect();
        if check_areas {
            for (_, mark) in &found.marks {
                match mark {
                    Mark::Path {
                        bounds,
                        fill_pattern,
                        stroke_pattern,
                        ..
                    } => {
                        for name in [fill_pattern, stroke_pattern].into_iter().flatten() {
                            self.pattern_area(
                                overlay,
                                resources,
                                name,
                                *bounds,
                                ctm,
                                stack,
                                &mut painted,
                            )?;
                        }
                    }
                    Mark::PatternPaint { name, bounds, .. } => {
                        self.pattern_area(
                            overlay,
                            resources,
                            name,
                            *bounds,
                            ctm,
                            stack,
                            &mut painted,
                        )?;
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::with_capacity(found.glyphs.len());
        let mut actual_spans = Vec::new();
        let mut new_index = vec![0usize; found.glyphs.len()];
        let mut glyphs = found.glyphs.into_iter().enumerate().peekable();
        for &(index, ref mark) in &found.marks {
            let Mark::Form { r, ctm, .. } = mark else {
                continue;
            };
            while glyphs.peek().is_some_and(|(_, glyph)| glyph.item < index) {
                if let Some((old_idx, glyph)) = glyphs.next() {
                    new_index[old_idx] = out.len();
                    out.push(glyph);
                }
            }
            if stack.contains(r) {
                continue;
            }
            if stack.len() >= overlay.limits().max_depth {
                self.unchecked.insert(*r);
                continue;
            }
            let Some((form, own)) = self.form(overlay, *r)? else {
                continue;
            };
            let own = own.unwrap_or_else(|| resources.clone());
            stack.push(*r);
            let inner = self.glyphs(overlay, &form, &[*r], &own, *ctm, stack, check_areas)?;
            stack.pop();
            let base = out.len();
            out.extend(inner.glyphs);
            actual_spans.extend(
                inner
                    .actual_spans
                    .into_iter()
                    .map(|(range, text)| (range.start + base..range.end + base, text)),
            );
            painted.extend(inner.painted);
        }
        for (old_idx, glyph) in glyphs {
            new_index[old_idx] = out.len();
            out.push(glyph);
        }
        for (_, mark) in &found.marks {
            if let Mark::Marked {
                glyphs: range,
                actual_text: Some(text),
                ..
            } = mark
                && !range.is_empty()
                && range.end <= new_index.len()
            {
                let start = new_index[range.start];
                let end = new_index[range.end - 1] + 1;
                actual_spans.push((start..end, text.clone()));
            }
        }
        Ok(Shown {
            glyphs: out,
            actual_spans,
            painted,
        })
    }

    #[expect(clippy::too_many_arguments)]
    fn pattern_area(
        &mut self,
        overlay: &Overlay<'_, '_>,
        resources: &Dict,
        name: &Name,
        paint_bounds: Bounds,
        base_ctm: Matrix,
        stack: &mut Vec<ObjRef>,
        painted: &mut Vec<Bounds>,
    ) -> Result<()> {
        let Some(patterns) = overlay.dict(resources.get(b"Pattern"))? else {
            return Ok(());
        };
        let entry = patterns.get(name.as_bytes());
        let Some((r, stream)) = overlay.stream(entry)? else {
            if let Some(dict) = overlay.dict(entry)?
                && dict.get_int(b"PatternType") == Some(2)
            {
                painted.push(paint_bounds);
            }
            return Ok(());
        };
        if stream.dict.get_int(b"PatternType") == Some(2) {
            painted.push(paint_bounds);
            return Ok(());
        }
        if stream.dict.get_int(b"PatternType") != Some(1) {
            return Ok(());
        }
        if stack.contains(&r) {
            return Ok(());
        }
        if stack.len() >= overlay.limits().max_depth {
            self.unchecked.insert(r);
            painted.push(paint_bounds);
            return Ok(());
        }
        let Some(data) = self.content(overlay, r, &stream)? else {
            painted.push(paint_bounds);
            return Ok(());
        };
        let Some(tiling) = TilingPattern::from_dict(overlay, &stream.dict)? else {
            painted.push(paint_bounds);
            return Ok(());
        };
        let pat_resources = overlay
            .dict(stream.dict.get(b"Resources"))?
            .unwrap_or_default();
        match tiling.tile_matrices(paint_bounds, base_ctm) {
            TileSpan::Tiles(matrices) => {
                for tile_ctm in matrices {
                    stack.push(r);
                    let inner =
                        self.glyphs(overlay, &data, &[r], &pat_resources, tile_ctm, stack, true)?;
                    stack.pop();
                    for bounds in inner
                        .glyphs
                        .iter()
                        .map(|glyph| glyph.bounds)
                        .chain(inner.painted)
                    {
                        if !bounds.is_finite() {
                            painted.push(paint_bounds);
                        } else if let Some(clipped) = bounds.intersection(paint_bounds) {
                            painted.push(clipped);
                        }
                    }
                }
            }
            TileSpan::TooMany => {
                let single_ctm = tiling.matrix.then(base_ctm);
                stack.push(r);
                let inner = self.glyphs(
                    overlay,
                    &data,
                    &[r],
                    &pat_resources,
                    single_ctm,
                    stack,
                    true,
                )?;
                stack.pop();
                if !inner.glyphs.is_empty() || !inner.painted.is_empty() {
                    painted.push(paint_bounds);
                }
            }
        }
        Ok(())
    }

    fn inline_images(&mut self, items: &[Item], owners: &[ObjRef], doc: &CosDoc<'_>) -> Result<()> {
        let Some(&r) = owners.first() else {
            return Ok(());
        };
        if self.patterns.is_empty() && self.reader.is_none() {
            return Ok(());
        }
        let mut images = Vec::new();
        for item in items {
            if let Item::Image { dict, data } = item {
                images.push(inline_image(dict, data, doc)?);
            }
        }
        for image in images {
            match image {
                Some((data, codec)) => {
                    self.data(r, &data, &codec, false);
                    self.image(r, &data, &codec);
                }
                None => {
                    self.unchecked.insert(r);
                }
            }
        }
        Ok(())
    }

    /// Reads the operands that show no text. The check of the bytes finds
    /// each other text of the content.
    fn operands(&mut self, items: &[Item], unused: &Unused, data: &[u8], owners: &[ObjRef]) {
        if let Some(reader) = &mut self.reader {
            if reader.content(items, unused, data).is_none() {
                self.unchecked.extend(owners.first().copied());
            }
            return;
        }
        let own = items.iter().flat_map(|item| match item {
            Item::Op { operands, operator } => {
                let operands = operands.iter();
                Some(operands.filter(|operand| !is_shown_text(operator, operand)))
            }
            Item::Image { .. } => None,
        });
        for operand in own.flatten().chain(&unused.operands) {
            for (index, pattern) in self.patterns.iter().enumerate() {
                if holds_text(pattern, operand) {
                    self.leak(index, self.shown_at(owners));
                }
            }
        }
    }
}

struct Closure<'c, 's> {
    doc: &'c CosDoc<'s>,
    changed: &'c dyn Fn(u32) -> bool,
    found: CosMap<ObjRef, bool>,
}

impl<'c, 's> Closure<'c, 's> {
    fn new(doc: &'c CosDoc<'s>, changed: &'c dyn Fn(u32) -> bool) -> Self {
        Closure {
            doc,
            changed,
            found: CosMap::new(),
        }
    }

    fn page_changed(&mut self, page: &Page) -> Result<bool> {
        if self.number_changed(page.r.num) {
            return Ok(true);
        }
        for key in [&b"Contents"[..], b"Resources", b"Annots"] {
            if let Some(value) = page.get(key)
                && self.object_changed(value, 0)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn number_changed(&self, num: u32) -> bool {
        let holder = match self.doc.xref_entry(num) {
            Some(XrefEntry::Compressed { stream, .. }) => (self.changed)(stream),
            _ => false,
        };
        holder || (self.changed)(num)
    }

    fn object_changed(&mut self, object: &Object, depth: usize) -> Result<bool> {
        let mut refs = Vec::new();
        shown_refs(object, &mut refs);
        for r in refs {
            if self.ref_changed(r, depth)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn ref_changed(&mut self, r: ObjRef, depth: usize) -> Result<bool> {
        if let Some(&found) = self.found.get(&r) {
            return Ok(found);
        }
        self.found.insert(r, true);
        if depth >= self.doc.limits().max_ref_depth || self.number_changed(r.num) {
            return Ok(true);
        }
        let Some(found) = skip_damage(self.doc.get_object(r))? else {
            return Ok(true);
        };
        let changed = match found {
            Indirect::Object(object) => self.object_changed(&object, depth + 1)?,
            Indirect::Stream(stream) => {
                self.object_changed(&Object::Dict(stream.dict), depth + 1)?
            }
        };
        self.found.insert(r, changed);
        Ok(changed)
    }
}

/// Collects the references of `object` that can change the text of a page.
/// These are all references except the links of an annotation to other
/// objects (ISO 32000-1, Tables 164, 170, 173 and 188).
fn shown_refs(object: &Object, refs: &mut Vec<ObjRef>) {
    const OTHER: [&[u8]; 6] = [b"Parent", b"P", b"Dest", b"A", b"AA", b"Popup"];
    let annotation = |dict: &Dict| matches!(dict.get(b"Rect"), Some(Object::Array(_)));
    match object {
        Object::Dict(dict) => dict
            .iter()
            .filter(|(key, _)| !annotation(dict) || !OTHER.contains(&key.as_bytes()))
            .for_each(|(_, value)| shown_refs(value, refs)),
        Object::Array(items) => items.iter().for_each(|item| shown_refs(item, refs)),
        other => collect_refs(other, refs),
    }
}

fn holds_text(pattern: &Pattern, object: &Object) -> bool {
    match object {
        Object::Name(name) => pattern::in_name(pattern, name),
        Object::String(string) => {
            pattern::in_text(pattern, &text::decode(&string.bytes))
                || pattern::in_bytes(pattern, &string.bytes)
        }
        Object::Array(items) => items.iter().any(|item| holds_text(pattern, item)),
        Object::Dict(dict) => dict
            .iter()
            .any(|(key, value)| pattern::in_name(pattern, key) || holds_text(pattern, value)),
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
