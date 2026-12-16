//! Redaction that removes content from the file, and a check that a file
//! holds no text of a list.
//!
//! [`redact_pdf`] does not draw a box over intact content. It removes each
//! glyph, path and image that a target covers from the content streams and
//! the form XObjects, removes the matched text from each string, and writes
//! a new file with no earlier revision. [`verify_redaction`] looks for the
//! text in the bytes of the file, in each object of each revision, in each
//! decoded stream and in the text of each page.

mod pattern;
mod rewrite;
mod verify;
mod walk;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

pub use verify::{LeakPlace, RedactionLeak, RedactionReport, verify_redaction};

use crate::content;
use crate::doc::CosDoc;
use crate::edit::Rect;
use crate::error::{CosError, Result, skip_damage};
use crate::font::{Font, StandardFont};
use crate::forms::FieldTree;
use crate::forms::flatten::remove_nodes;
use crate::geometry::{Bounds, Matrix, number};
use crate::object::{Dict, ObjRef, Object, PdfString};
use crate::output::Layout;
use crate::overlay::{Node, Overlay, Rewrite, Stream};
use crate::page_edit::{PageEdit, content_refs};
use crate::pages::Page;
use crate::text::{self, text_string};
use pattern::Pattern;
use rewrite::{Redactor, encoded};

/// What [`redact_pdf`] removes.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum RedactTarget {
    /// Each glyph, path, image and annotation that a rectangle of a page
    /// overlaps.
    Region {
        /// The 1-based number of the page.
        page: usize,
        /// The rectangle in default user space units.
        rect: Rect,
    },
    /// Each occurrence of a text, with any whitespace between its
    /// characters.
    Text {
        /// The text.
        text: String,
        /// Matches the text in any case.
        ignore_case: bool,
    },
}

/// How [`redact_pdf`] marks the removed content.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RedactOptions {
    /// The red, green and blue components of the box that [`redact_pdf`]
    /// paints over each removed area, or `None` for no box.
    pub fill: Option<[f64; 3]>,
    /// The text in the box of each region, such as `REDACTED`.
    pub label: Option<String>,
    /// Also removes the text from the XMP metadata streams.
    pub metadata: bool,
}

impl Default for RedactOptions {
    /// Returns black boxes with no label, and the removal of the text from
    /// the XMP metadata.
    fn default() -> Self {
        RedactOptions {
            fill: Some([0.0; 3]),
            label: None,
            metadata: true,
        }
    }
}

/// The counts of one [`redact_pdf`] run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RedactStats {
    /// The glyphs that left a content stream.
    pub glyphs: u64,
    /// The images that left a content stream.
    pub images: u64,
    /// The paths that left a content stream, or became a clip only.
    pub paths: u64,
    /// The annotations that left a page.
    pub annotations: u64,
    /// The strings that lost text.
    pub strings: u64,
    /// The streams other than content that lost text, or that became
    /// empty because they held the text.
    pub streams: u64,
}

/// The filters of image data that the crate cannot decode.
pub(crate) const IMAGE_FILTERS: [&[u8]; 4] = [
    b"DCTDecode",
    b"JPXDecode",
    b"JBIG2Decode",
    b"CCITTFaxDecode",
];

/// Removes the content of each target from `doc`, and writes a new file
/// with no earlier revision to `out`.
///
/// A text target removes the glyphs of each match from the content of
/// each page, of each form XObject and of each annotation appearance. The
/// next glyphs keep their places. It also removes the text from each
/// string, such as the document information, an outline title or an
/// annotation `/Contents`, from the XMP metadata, and it empties each other
/// stream that holds the text. A region target removes each glyph, path,
/// image and annotation that the rectangle overlaps. A page with a removed
/// area gets a box of [`RedactOptions::fill`], and the page thumbnail
/// goes.
///
/// # Errors
///
/// [`CosError::Invalid`] for a text target with no character other than
/// whitespace, or a fill component outside 0 to 1. [`CosError::Page`] for
/// a region on a page that the document does not have, and for a page
/// whose content cannot be decoded, because its text cannot be removed.
/// [`CosError::Limit`] when a form XObject nests deeper than
/// [`CosLimits::max_depth`](crate::CosLimits::max_depth), or when the new
/// file passes a limit, with no output. The errors of a read of an object.
pub fn redact_pdf(
    doc: &CosDoc<'_>,
    targets: &[RedactTarget],
    options: &RedactOptions,
    out: &mut dyn Write,
) -> Result<RedactStats> {
    let pages = doc.pages()?;
    let mut patterns = Vec::new();
    let mut regions: BTreeMap<usize, Vec<Bounds>> = BTreeMap::new();
    for target in targets {
        match target {
            RedactTarget::Region { page, rect } => {
                if !(1..=pages.len()).contains(page) {
                    return Err(CosError::Page {
                        number: *page,
                        reason: "the document has no page with this number",
                    });
                }
                regions
                    .entry(page - 1)
                    .or_default()
                    .push(Bounds::of_rect(*rect));
            }
            RedactTarget::Text { text, ignore_case } => {
                patterns.push(Pattern::new(text, *ignore_case).ok_or(CosError::Invalid(
                    "a text target has no character other than whitespace",
                ))?)
            }
        }
    }
    if let Some(fill) = options.fill
        && !fill.iter().all(|part| (0.0..=1.0).contains(part))
    {
        return Err(CosError::Invalid(
            "a fill component is not a number from 0 to 1",
        ));
    }
    let mut overlay = Overlay::new(doc);
    let tree = FieldTree::read(&overlay)?;
    let mut run = Run {
        redactor: Redactor::new(&patterns),
        patterns: &patterns,
        options,
        done: BTreeSet::new(),
        gone: BTreeSet::new(),
        stats: RedactStats::default(),
    };
    for (index, page) in pages.iter().enumerate() {
        let empty = Vec::new();
        let regions = regions.get(&index).unwrap_or(&empty);
        run.page(&mut overlay, page, index + 1, regions)?;
    }
    if let Some(tree) = &tree {
        let widgets: Vec<ObjRef> = run
            .gone
            .iter()
            .copied()
            .filter(|r| tree.parents.contains_key(r))
            .collect();
        if !widgets.is_empty() {
            remove_nodes(&mut overlay, tree, &widgets)?;
        }
    }
    if !patterns.is_empty() {
        run.sweep(&mut overlay)?;
    }
    let rewrite = Rewrite {
        layout: Layout::Plain,
        redirects: BTreeMap::new(),
        keep_id: false,
    };
    overlay.write_rewrite(&rewrite, out)?;
    let found = run.redactor.stats;
    Ok(RedactStats {
        glyphs: found.glyphs,
        images: found.images,
        paths: found.paths,
        strings: found.strings + run.stats.strings,
        ..run.stats
    })
}

struct Run<'r> {
    redactor: Redactor<'r>,
    patterns: &'r [Pattern],
    options: &'r RedactOptions,
    /// The streams that the redaction already wrote, which the sweep of
    /// the streams skips.
    done: BTreeSet<ObjRef>,
    /// The annotations that left their page.
    gone: BTreeSet<ObjRef>,
    stats: RedactStats,
}

impl Run<'_> {
    fn page(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        page: &Page,
        number: usize,
        regions: &[Bounds],
    ) -> Result<()> {
        overlay.limits().check()?;
        self.redactor.next_page();
        let mut dict = match overlay.changed(page.r) {
            Some(Node::Object(Object::Dict(dict))) => dict.clone(),
            _ => page.dict.clone(),
        };
        let refuse = || CosError::Page {
            number,
            reason: "a content stream of the page cannot be decoded",
        };
        let mut data = Vec::new();
        for r in content_refs(overlay, dict.get(b"Contents"))? {
            let (_, stream) = overlay.stream(Some(&Object::Ref(r)))?.ok_or_else(refuse)?;
            data.extend(skip_damage(overlay.decode(&stream))?.ok_or_else(refuse)?);
            data.push(b'\n');
        }
        let items = skip_damage(content::parse(&data, overlay.limits()))?.ok_or_else(refuse)?;
        let value = dict
            .get(b"Resources")
            .or_else(|| page.inherited(b"Resources"));
        let resources = overlay.dict(value)?.unwrap_or_default();
        let outcome = self
            .redactor
            .redact(overlay, items, resources, Matrix::IDENTITY, regions)?;
        if outcome.changed || !regions.is_empty() {
            let r = overlay.add(Node::Stream(encoded(Dict::new(), &outcome.items)?))?;
            self.done.insert(r);
            dict.insert("Contents", Object::Ref(r));
            dict.insert("Resources", Object::Dict(outcome.resources));
        }
        dict.remove(b"Thumb");
        let annots = overlay.array(dict.get(b"Annots"))?.unwrap_or_default();
        let mut kept = Vec::with_capacity(annots.len());
        for annot in &annots {
            if self.keeps_annotation(overlay, annot, regions)? {
                kept.push(annot.clone());
            }
        }
        if kept.len() < annots.len() {
            match kept.is_empty() {
                true => dict.remove(b"Annots"),
                false => dict.insert("Annots", Object::Array(kept)),
            };
        }
        overlay.set_object(page.r, Object::Dict(dict));
        let mut boxes: Vec<(Bounds, bool)> = regions.iter().map(|region| (*region, true)).collect();
        boxes.extend(outcome.boxes.iter().map(|cover| (*cover, false)));
        match self.options.fill {
            Some(fill) if !boxes.is_empty() => self.paint(overlay, page, fill, &boxes),
            _ => Ok(()),
        }
    }

    /// Returns `false` for an annotation that a region overlaps, or whose
    /// parent left. Redacts the appearance streams of an annotation that
    /// stays.
    fn keeps_annotation(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        annot: &Object,
        regions: &[Bounds],
    ) -> Result<bool> {
        let Some(dict) = overlay.dict(Some(annot))? else {
            return Ok(true);
        };
        let rect = overlay
            .array(dict.get(b"Rect"))?
            .and_then(|rect| Bounds::from_objects(&rect));
        let covered = rect.is_some_and(|rect| regions.iter().any(|region| region.overlaps(rect)));
        let orphan = dict
            .get_ref(b"Parent")
            .is_some_and(|parent| self.gone.contains(&parent));
        if covered || orphan {
            if let Some(r) = annot.as_reference() {
                self.gone.insert(r);
            }
            self.stats.annotations += 1;
            return Ok(false);
        }
        if self.patterns.is_empty() {
            return Ok(true);
        }
        let Some(appearances) = overlay.dict(dict.get(b"AP"))? else {
            return Ok(true);
        };
        for (_, value) in appearances.iter() {
            let mut streams = Vec::new();
            match overlay.stream(Some(value))? {
                Some((r, _)) => streams.push(r),
                None => {
                    for (_, state) in overlay.dict(Some(value))?.unwrap_or_default().iter() {
                        streams.extend(state.as_reference());
                    }
                }
            }
            for r in streams {
                if self.done.insert(r) {
                    self.redactor.appearance(overlay, r)?;
                }
            }
        }
        Ok(true)
    }

    /// Paints a box over each area, with the label in each region box.
    fn paint(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        page: &Page,
        fill: [f64; 3],
        boxes: &[(Bounds, bool)],
    ) -> Result<()> {
        let mut edit = PageEdit::new(overlay, page)?;
        let mut drawn = b"q\n".to_vec();
        drawn.extend(content::op_bytes(b"rg", &fill.map(number)));
        for (area, _) in boxes {
            drawn.extend(content::op_bytes(
                b"re",
                &[
                    number(area.x0),
                    number(area.y0),
                    number(area.width()),
                    number(area.height()),
                ],
            ));
            drawn.extend_from_slice(b"f\n");
        }
        let label = self
            .options
            .label
            .as_deref()
            .filter(|label| !label.is_empty());
        if let Some(label) = label {
            let font = Font::standard(StandardFont::Helvetica);
            let encoded = font.encode(label);
            let width = font.text_width(&encoded) / 1000.0;
            let name = edit.add_resource(
                overlay,
                "Font",
                "F",
                Object::Dict(StandardFont::Helvetica.dict()),
            )?;
            let light = 0.299 * fill[0] + 0.587 * fill[1] + 0.114 * fill[2] < 0.5;
            drawn.extend(content::op_bytes(b"g", &[Object::Int(i64::from(light))]));
            for (area, _) in boxes.iter().filter(|(_, region)| *region) {
                let size =
                    (area.height() * 0.6).min(area.width() * 0.9 / width.max(f64::MIN_POSITIVE));
                if size < 4.0 {
                    continue;
                }
                let x = area.x0 + (area.width() - width * size) / 2.0;
                let y = area.y0 + (area.height() - size * 0.7) / 2.0;
                drawn.extend_from_slice(b"BT\n");
                drawn.extend(content::op_bytes(
                    b"Tf",
                    &[Object::Name(name.clone()), number(size)],
                ));
                drawn.extend(content::op_bytes(b"Td", &[number(x), number(y)]));
                drawn.extend(content::op_bytes(
                    b"Tj",
                    &[Object::String(PdfString::literal(encoded.clone()))],
                ));
                drawn.extend_from_slice(b"ET\n");
            }
        }
        drawn.extend_from_slice(b"Q\n");
        edit.draw_over(&drawn);
        edit.finish(overlay)
    }

    /// Removes the text from each string of each object that the catalog
    /// and the document information reach, and from each stream that the
    /// page walk did not write.
    fn sweep(&mut self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        if let Some(info @ Object::Dict(_)) = overlay.info().cloned()
            && let Some(clean) = self.scrub(&info)
        {
            overlay.set_info(Some(clean));
        }
        for r in overlay.reachable()? {
            overlay.limits().check()?;
            match overlay.get(r)? {
                Node::Object(object) => {
                    if let Some(clean) = self.scrub(&object) {
                        overlay.set_object(r, clean);
                    }
                }
                Node::Stream(mut stream) => {
                    let mut changed = false;
                    if let Some(Object::Dict(clean)) =
                        self.scrub(&Object::Dict(stream.dict.clone()))
                    {
                        stream.dict = clean;
                        changed = true;
                    }
                    if !self.done.contains(&r)
                        && let Some(clean) = self.scrub_stream(overlay, &stream)?
                    {
                        stream = clean;
                        changed = true;
                    }
                    if changed {
                        overlay.set(r, Node::Stream(stream));
                    }
                }
            }
        }
        Ok(())
    }

    fn scrub(&mut self, object: &Object) -> Option<Object> {
        match object {
            Object::String(string) => {
                let clean = pattern::scrub(self.patterns, &text::decode(&string.bytes))?;
                self.stats.strings += 1;
                Some(Object::String(text_string(&clean)))
            }
            Object::Array(items) => {
                let mut changed = false;
                let clean = items
                    .iter()
                    .map(|item| match self.scrub(item) {
                        Some(clean) => {
                            changed = true;
                            clean
                        }
                        None => item.clone(),
                    })
                    .collect();
                changed.then_some(Object::Array(clean))
            }
            Object::Dict(dict) => {
                let mut changed = false;
                let mut clean = Dict::new();
                for (key, value) in dict.iter() {
                    let value = match self.scrub(value) {
                        Some(value) => {
                            changed = true;
                            value
                        }
                        None => value.clone(),
                    };
                    clean.insert(key.clone(), value);
                }
                changed.then_some(Object::Dict(clean))
            }
            _ => None,
        }
    }

    /// Removes the text from an XMP stream, and empties another stream
    /// that holds the text. A stream that cannot be decoded stays, and
    /// [`verify_redaction`] lists it.
    fn scrub_stream(
        &mut self,
        overlay: &Overlay<'_, '_>,
        stream: &Stream,
    ) -> Result<Option<Stream>> {
        let image = stream
            .dict
            .get_name(b"Filter")
            .is_some_and(|filter| IMAGE_FILTERS.contains(&filter.as_bytes()));
        if image {
            return Ok(None);
        }
        let Some(data) = skip_damage(overlay.decode(stream))? else {
            return Ok(None);
        };
        let mut dict = stream.dict.clone();
        for key in [&b"Filter"[..], b"DecodeParms", b"Length", b"DL"] {
            dict.remove(key);
        }
        if stream.dict.has_name(b"Type", b"Metadata") {
            if !self.options.metadata {
                return Ok(None);
            }
            let Some(clean) = pattern::scrub(self.patterns, &String::from_utf8_lossy(&data)) else {
                return Ok(None);
            };
            self.stats.streams += 1;
            return Ok(Some(Stream::owned(dict, clean.into_bytes())));
        }
        if !self
            .patterns
            .iter()
            .any(|pattern| pattern::holds(pattern, &data))
        {
            return Ok(None);
        }
        self.stats.streams += 1;
        Ok(Some(Stream::owned(dict, Vec::new())))
    }
}
