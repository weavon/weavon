mod cmap_text;
mod font_file;
mod jpeg;
mod names;
mod packet;
mod pattern;
mod rewrite;
mod structure;
mod verify;
mod walk;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::ops::Range;

pub use verify::{LeakPlace, RedactionLeak, RedactionReport, verify_redaction};

use weavon_core::byte_source::SliceSource;

use crate::content;
use crate::doc::CosDoc;
use crate::edit::Rect;
use crate::error::{CosError, Result, skip_damage};
use crate::filters::flate_encode;
use crate::font::{Font, StandardFont};
use crate::forms::FieldTree;
use crate::forms::flatten::prune_field_tree;
use crate::geometry::{Bounds, Matrix, number};
use crate::limits::Limit;
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::output::Layout;
use crate::overlay::{Node, Overlay, Rewrite, Stream};
use crate::page_edit::{PageEdit, content_refs, join_content};
use crate::pages::{Page, PageTree};
use crate::stream::{self, Codec};
use crate::text::{self, text_string};
use pattern::Pattern;
use rewrite::{Redactor, encoded};
use structure::{Removed, redact_structure};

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
    /// The shadings that left a content stream.
    pub shadings: u64,
    /// The annotations that left a page.
    pub annotations: u64,
    /// The strings that lost text.
    pub strings: u64,
    /// The streams other than content that lost text, or that became
    /// empty because they held the text.
    pub streams: u64,
    /// The streams and the inline images that the redaction cannot decode
    /// or parse, and the font programs and the images whose data holds the
    /// text in a place that the redaction cannot change, such as a glyph
    /// outline. A match in them stays, and [`verify_redaction`] reports them.
    pub unchecked: u64,
}

/// The keys that name a stream of glyph programs or glyph numbers. These
/// are the embedded font programs of a font descriptor (ISO 32000-1,
/// Table 122) and the map of a CIDFont from CIDs to glyphs (Table 117).
const GLYPH_DATA_KEYS: [&[u8]; 4] = [b"FontFile", b"FontFile2", b"FontFile3", b"CIDToGIDMap"];

#[derive(Default)]
pub(crate) struct GlyphData {
    /// The streams that hold glyph data.
    pub(crate) programs: BTreeSet<ObjRef>,
    /// The CMap streams (ISO 32000-1, 9.7.5.3 and 9.10.3).
    pub(crate) maps: BTreeSet<ObjRef>,
}

pub(crate) fn glyph_data(
    overlay: &Overlay<'_, '_>,
    reachable: &BTreeSet<ObjRef>,
) -> Result<GlyphData> {
    let mut found = GlyphData::default();
    for &r in reachable {
        let node = overlay.get(r)?;
        let Some(top) = node.dict() else {
            continue;
        };
        let mut dicts = vec![(top, matches!(node, Node::Object(_)))];
        let mut values = Vec::new();
        while let Some((dict, names_programs)) = dicts.pop() {
            if names_programs {
                let programs = GLYPH_DATA_KEYS.iter().filter_map(|key| dict.get_ref(key));
                found.programs.extend(programs);
            }
            if dict.has_name(b"Type", b"Font") {
                found.maps.extend(dict.get_ref(b"ToUnicode"));
                found.maps.extend(dict.get_ref(b"Encoding"));
            }
            if dict.has_name(b"Type", b"CMap") {
                found.maps.extend(dict.get_ref(b"UseCMap"));
            }
            values.extend(dict.iter().map(|(_, value)| value));
            while let Some(value) = values.pop() {
                match value {
                    Object::Dict(inner) => dicts.push((inner, true)),
                    Object::Array(items) => values.extend(items),
                    _ => {}
                }
            }
        }
    }
    Ok(found)
}

/// The data of an inline image before its image codec, with the codec,
/// or `None` when its filters cannot decode it.
pub(crate) fn inline_image(
    dict: &Dict,
    data: &[u8],
    doc: &CosDoc<'_>,
) -> Result<Option<(Vec<u8>, Codec)>> {
    let mut filters = Dict::new();
    for (short, key) in [(&b"F"[..], "Filter"), (b"DP", "DecodeParms")] {
        if let Some(value) = dict.get(short).or_else(|| dict.get(key.as_bytes())) {
            filters.insert(key, value.clone());
        }
    }
    let direct = &mut |value: &Object| Ok(value.clone());
    let Some((steps, codec)) = readable(stream::split_at_image_codec(&filters, 0, direct))? else {
        return Ok(None);
    };
    let source = SliceSource(data);
    let decoded = doc.decode_counted(None, |limits| {
        stream::decode_data(&source, 0, data.len() as u64, &steps, limits)
    });
    Ok(readable(decoded)?.map(|data| (data, codec)))
}

/// Gives `None` for an error of the data, and the error for a stop of the
/// read or the document budget.
pub(crate) fn readable<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(
            error @ (CosError::Cancelled
            | CosError::Timeout
            | CosError::Io(_)
            | CosError::Limit(Limit::TotalDecodedLen)),
        ) => Err(error),
        Err(_) => Ok(None),
    }
}

pub(crate) fn image_text(codec: &Codec, data: &[u8]) -> Option<Vec<Range<usize>>> {
    let (name, _) = codec.first()?;
    match name.as_bytes() {
        b"DCTDecode" | b"DCT" => jpeg::text_parts(data),
        _ => None,
    }
}

/// Removes the content of each target from `doc`, and writes a new file
/// with no earlier revision to `out`.
///
/// A text target removes the glyphs of each match from the content of each
/// page, of each form XObject, tiling pattern and soft mask, and of each
/// annotation appearance. The next glyphs keep their places. An inline image
/// whose decoded data holds the text leaves the content. Content that
/// holds the text in other bytes, such as in a comment, gets new bytes from
/// its operations. A text target also removes the text from each string, such
/// as the document information, an outline title or an annotation `/Contents`,
/// from the XMP metadata, from the application and comment segments of a JPEG
/// image and from the comments of a character map. A date, a language and an
/// XMP property with a fixed syntax go as a whole. The redaction empties the
/// `name` table of a font file and each other stream that holds the text. A
/// name that holds the text gets a new name when it names a destination or
/// when its bytes need an escape. A region target removes each glyph, path, image,
/// shading and annotation that the rectangle overlaps. A page with a removed
/// area gets a box of [`RedactOptions::fill`], which is an artifact, and the
/// page thumbnail goes.
///
/// Each page gets the resources that it inherits, and the page tree nodes
/// lose theirs. The resources of a changed page or form keep only the
/// XObjects and the shadings that its content draws, so a removed image
/// and the form that a redacted copy replaces leave the file. The
/// replacement text, the alternate description and the expansion of
/// marked content that lost content go, in the content, in its property
/// list and in the structure tree, with the structure elements above it.
/// A figure or a formula that loses its description gets `Redacted`,
/// because PDF/UA-1 needs one.
/// The structure tree loses each reference to a removed annotation. A
/// stream that the redaction cannot decode or parse stays, and
/// [`RedactStats::unchecked`] counts it.
///
/// # Errors
///
/// [`CosError::Invalid`] for a text target with no character other than
/// whitespace, a fill component outside 0 to 1, or a label with a
/// character that Helvetica cannot show. [`CosError::Page`] for
/// a region on a page that the document does not have, and for a page
/// whose content cannot be decoded, because its text cannot be removed.
/// [`CosError::Limit`] when a form XObject or the structure tree nests
/// deeper than [`CosLimits::max_depth`](crate::CosLimits::max_depth), when
/// the content streams of a page pass
/// [`CosLimits::max_decoded_len`](crate::CosLimits::max_decoded_len)
/// together, or when the new file passes a limit, with no output. The
/// errors of a read of an object.
pub fn redact_pdf(
    doc: &CosDoc<'_>,
    targets: &[RedactTarget],
    options: &RedactOptions,
    out: &mut dyn Write,
) -> Result<RedactStats> {
    let PageTree { pages, nodes } = doc.page_tree(doc.limits())?;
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
    let label = match options.label.as_deref().filter(|label| !label.is_empty()) {
        Some(label) => Some(
            Font::standard(StandardFont::Helvetica)
                .encode(label)
                .ok_or(CosError::Invalid(
                    "Helvetica has no glyph for a character of the label",
                ))?,
        ),
        None => None,
    };
    let mut overlay = Overlay::new(doc);
    let tree = FieldTree::read(&overlay)?;
    let mut run = Run {
        redactor: Redactor::new(&patterns),
        patterns: &patterns,
        options,
        label,
        removed: BTreeSet::new(),
        stats: RedactStats::default(),
    };
    if !patterns.is_empty() {
        run.redactor.names.read(&overlay)?;
    }
    for (index, page) in pages.iter().enumerate() {
        let empty = Vec::new();
        let regions = regions.get(&index).unwrap_or(&empty);
        run.page(&mut overlay, page, index + 1, regions)?;
    }
    for node in nodes.iter() {
        if let Some(mut dict) = overlay.dict(Some(&Object::Ref(node.r)))?
            && dict.remove(b"Resources").is_some()
        {
            overlay.set_object(node.r, Object::Dict(dict));
        }
    }
    if let Some(tree) = &tree {
        let widgets: Vec<ObjRef> = run
            .removed
            .iter()
            .copied()
            .filter(|r| tree.parents.contains_key(r))
            .collect();
        if !widgets.is_empty() {
            prune_field_tree(&mut overlay, tree, &widgets)?;
        }
    }
    let removed = Removed {
        annotations: &run.removed,
        lost_spans: &run.redactor.lost,
        copies: &run.redactor.copies,
        patterns: &patterns,
    };
    run.stats.strings += redact_structure(&mut overlay, &removed)?;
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
        shadings: found.shadings,
        strings: found.strings + run.stats.strings,
        unchecked: found.unchecked + run.stats.unchecked,
        ..run.stats
    })
}

struct Run<'r> {
    redactor: Redactor<'r>,
    patterns: &'r [Pattern],
    options: &'r RedactOptions,
    label: Option<Vec<u8>>,
    removed: BTreeSet<ObjRef>,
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
        self.redactor.next_page(page.r);
        let mut dict = match overlay.changed(page.r) {
            Some(Node::Object(Object::Dict(dict))) => dict.clone(),
            _ => page.dict.clone(),
        };
        if let Some(inherited) = page.inherited(b"Resources") {
            dict.insert("Resources", inherited.clone());
        }
        let refuse = || CosError::Page {
            number,
            reason: "a content stream of the page cannot be decoded",
        };
        let mut data = Vec::new();
        for r in content_refs(overlay, dict.get(b"Contents"))? {
            let (_, stream) = overlay.stream(Some(&Object::Ref(r)))?.ok_or_else(refuse)?;
            let part = skip_damage(overlay.decode(&stream))?.ok_or_else(refuse)?;
            join_content(&mut data, &part, overlay.limits())?;
        }
        let items = skip_damage(content::parse(&data, overlay.limits()))?.ok_or_else(refuse)?;
        let stale = self.redactor.holds_pattern(&data);
        let resources = overlay.dict(dict.get(b"Resources"))?.unwrap_or_default();
        let mut outcome =
            self.redactor
                .redact(overlay, items, resources, Matrix::IDENTITY, regions)?;
        let renamed = self.redactor.names.rename_items(&mut outcome.items);
        if outcome.changed || stale || renamed || !regions.is_empty() {
            let r = overlay.add(Node::Stream(encoded(Dict::new(), &outcome.items)?))?;
            self.redactor.redacted.insert(r);
            dict.insert("Contents", Object::Ref(r));
            dict.insert("Resources", Object::Dict(outcome.resources));
        }
        dict.remove(b"Thumb");
        let annots = overlay.array(dict.get(b"Annots"))?.unwrap_or_default();
        let mut kept = Vec::with_capacity(annots.len());
        for annot in &annots {
            let Some(annot_dict) = overlay.dict(Some(annot))? else {
                kept.push(annot.clone());
                continue;
            };
            if self.removes_annotation(overlay, &annot_dict, regions)? {
                self.removed.extend(annot.as_reference());
                self.stats.annotations += 1;
            } else {
                self.redact_appearances(overlay, &annot_dict)?;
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

    fn removes_annotation(
        &self,
        overlay: &Overlay<'_, '_>,
        dict: &Dict,
        regions: &[Bounds],
    ) -> Result<bool> {
        let rect = overlay
            .array(dict.get(b"Rect"))?
            .and_then(|rect| Bounds::from_objects(&rect));
        let covered = rect.is_some_and(|rect| regions.iter().any(|region| region.overlaps(rect)));
        let orphan = dict
            .get_ref(b"Parent")
            .is_some_and(|parent| self.removed.contains(&parent));
        Ok(covered || orphan)
    }

    fn redact_appearances(&mut self, overlay: &mut Overlay<'_, '_>, dict: &Dict) -> Result<()> {
        if self.patterns.is_empty() {
            return Ok(());
        }
        let Some(appearances) = overlay.dict(dict.get(b"AP"))? else {
            return Ok(());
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
                if self.redactor.redacted.insert(r) {
                    self.redactor.appearance(overlay, r)?;
                }
            }
        }
        Ok(())
    }

    fn paint(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        page: &Page,
        fill: [f64; 3],
        boxes: &[(Bounds, bool)],
    ) -> Result<()> {
        let mut edit = PageEdit::new(overlay, page)?;
        let mut drawn = b"/Artifact BMC\nq\n".to_vec();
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
        if let Some(encoded) = &self.label {
            let font = Font::standard(StandardFont::Helvetica);
            let width = font.text_width(encoded) / 1000.0;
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
        drawn.extend_from_slice(b"Q\nEMC\n");
        edit.draw_over(&drawn);
        edit.finish(overlay)
    }

    fn sweep(&mut self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        if let Some(info @ Object::Dict(_)) = overlay.info().cloned()
            && let Some(clean) = self.scrub(&info)
        {
            overlay.set_info(Some(clean));
        }
        self.rename_destinations(overlay)?;
        self.redact_indirect_content(overlay)?;
        let reachable = overlay.reachable()?;
        let glyph_data = glyph_data(overlay, &reachable)?;
        for r in reachable {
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
                    let clean = if glyph_data.programs.contains(&r) {
                        self.scrub_program(overlay, &stream)?
                    } else if self.redactor.redacted.contains(&r) {
                        None
                    } else {
                        self.scrub_stream(overlay, &stream, glyph_data.maps.contains(&r))?
                    };
                    if let Some(clean) = clean {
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

    /// Renames the keys of the `/Dests` dictionary of the catalog (ISO
    /// 32000-1, 12.3.2.3).
    fn rename_destinations(&mut self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        let root = overlay.root()?;
        if let Some(mut catalog) = overlay.dict(Some(&Object::Ref(root)))?
            && let Some(dests) = overlay.dict(catalog.get(b"Dests"))?
        {
            let renamed = self.redactor.names.rename_destinations(&dests);
            if renamed != dests {
                catalog.insert("Dests", Object::Dict(renamed));
                overlay.set_object(root, Object::Dict(catalog));
            }
        }
        Ok(())
    }

    /// Redacts the text that a page shows through a tiling pattern, a soft
    /// mask or another stream that no `Do` operator draws.
    fn redact_indirect_content(&mut self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        for r in overlay.reachable()? {
            if self.redactor.walked.contains(&r) || self.redactor.redacted.contains(&r) {
                continue;
            }
            if let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))?
                && stream.dict.get(b"Resources").is_some()
                && let Some((data, codec)) = skip_damage(overlay.decode_to_codec(&stream))?
                && codec.is_empty()
                && content::shows_text(&data, overlay.limits())?
            {
                match skip_damage(content::parse(&data, overlay.limits()))? {
                    Some(_) => {
                        self.redactor.redacted.insert(r);
                        self.redactor.appearance(overlay, r)?;
                    }
                    None => self.stats.unchecked += 1,
                }
            }
        }
        Ok(())
    }

    fn scrub(&mut self, object: &Object) -> Option<Object> {
        match object {
            Object::Name(name) => {
                let new = self.redactor.names.escaped(name)?;
                self.stats.strings += 1;
                Some(Object::Name(new))
            }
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
                    if matches!(value, Object::String(_))
                        && matches!(
                            key.as_bytes(),
                            b"CreationDate" | b"ModDate" | b"M" | b"Lang"
                        )
                        && self.scrub(value).is_some()
                    {
                        changed = true;
                        continue;
                    }
                    let names = &mut self.redactor.names;
                    let new_key = names.escaped(key);
                    let new_value = match value {
                        Object::Name(dest) if matches!(key.as_bytes(), b"Dest" | b"D") => {
                            names.destination(dest).map(Object::Name)
                        }
                        _ => self.scrub(value),
                    };
                    changed |= new_key.is_some() || new_value.is_some();
                    clean.insert(
                        new_key.unwrap_or_else(|| key.clone()),
                        new_value.unwrap_or_else(|| value.clone()),
                    );
                }
                changed.then_some(Object::Dict(clean))
            }
            _ => None,
        }
    }

    /// Empties the `name` table of a font file that holds a text. A text in
    /// the glyph data counts as unchecked, because new glyph data changes
    /// each text that uses the font.
    fn scrub_program(
        &mut self,
        overlay: &Overlay<'_, '_>,
        stream: &Stream,
    ) -> Result<Option<Stream>> {
        let data = skip_damage(overlay.decode(stream))?;
        let holds = |data: &[u8]| self.redactor.holds_pattern(font_file::searchable(data));
        if data.as_ref().is_some_and(|data| !holds(data)) {
            return Ok(None);
        }
        let Some(clean) = data
            .and_then(|data| font_file::without_names(&data))
            .filter(|clean| !holds(clean))
        else {
            self.stats.unchecked += 1;
            return Ok(None);
        };
        self.stats.streams += 1;
        let mut dict = without_filters(&stream.dict);
        dict.insert("Filter", Object::Name(Name::from("FlateDecode")));
        Ok(Some(Stream::owned(dict, flate_encode(&clean)?)))
    }

    fn scrub_stream(
        &mut self,
        overlay: &Overlay<'_, '_>,
        stream: &Stream,
        is_map: bool,
    ) -> Result<Option<Stream>> {
        let Some((data, codec)) = skip_damage(overlay.decode_to_codec(stream))? else {
            self.stats.unchecked += 1;
            return Ok(None);
        };
        let mut dict = without_filters(&stream.dict);
        if !codec.is_empty() {
            return Ok(self.scrub_image(dict, &data, &codec));
        }
        let metadata = stream.dict.has_name(b"Type", b"Metadata");
        if metadata && !self.options.metadata {
            return Ok(None);
        }
        let held = self.redactor.holds_pattern(&data);
        if is_map {
            let clean = cmap_text::scrub(self.patterns, &data);
            if clean.is_none() && !held {
                return Ok(None);
            }
            self.stats.streams += u64::from(clean.is_some());
            dict.insert("Filter", Object::Name(Name::from("FlateDecode")));
            let data = flate_encode(&clean.unwrap_or(data))?;
            return Ok(Some(Stream::owned(dict, data)));
        }
        if !held {
            return Ok(None);
        }
        let clean = match metadata {
            true => packet::scrub(self.patterns, &data, overlay.limits())?,
            false => Some(Vec::new()),
        };
        self.stats.streams += u64::from(clean.is_some());
        Ok(clean.map(|clean| Stream::owned(dict, clean)))
    }

    fn scrub_image(&mut self, mut dict: Dict, data: &[u8], codec: &Codec) -> Option<Stream> {
        let Some(mut parts) = image_text(codec, data) else {
            self.stats.unchecked += u64::from(self.redactor.holds_pattern(data));
            return None;
        };
        parts.retain(|part| self.redactor.holds_pattern(&data[part.clone()]));
        if parts.is_empty() {
            return None;
        }
        self.stats.streams += 1;
        let mut clean = Vec::with_capacity(data.len());
        let mut at = 0;
        for part in parts {
            clean.extend_from_slice(&data[at..part.start]);
            at = part.end;
        }
        clean.extend_from_slice(&data[at..]);
        let (filters, parms): (Vec<Object>, Vec<Object>) = codec
            .iter()
            .map(|(name, parms)| {
                (
                    Object::Name(name.clone()),
                    parms.clone().map_or(Object::Null, Object::Dict),
                )
            })
            .unzip();
        dict.insert("Filter", Object::Array(filters));
        if parms.iter().any(|parms| *parms != Object::Null) {
            dict.insert("DecodeParms", Object::Array(parms));
        }
        Some(Stream::owned(dict, clean))
    }
}

fn without_filters(dict: &Dict) -> Dict {
    let mut dict = dict.clone();
    for key in [&b"Filter"[..], b"DecodeParms", b"Length", b"DL"] {
        dict.remove(key);
    }
    dict
}
