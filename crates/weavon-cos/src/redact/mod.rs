mod cmap_text;
mod font_file;
mod icc;
mod image;
mod markup;
mod names;
mod packet;
mod pattern;
mod plain;
mod rewrite;
mod structure;
mod uses;
mod verify;
mod walk;

use crate::gather::{Gather as _, Put as _};
use std::io::Write;

pub(crate) use markup::is_inline_element;
pub(crate) use packet::{names_in_packet, plain_packet};
pub use verify::{
    LeakPlace, PdfAudit, RedactionLeak, RedactionReport, RemainingText, audit_text,
    count_text_matches, remaining_text, verify_redaction,
};

use weavon_core::SortCold as _;
use weavon_core::byte_source::SliceSource;

use crate::content;
use crate::doc::CosDoc;
use crate::edit::Rect;
use crate::error::{CosError, CosResult, Fault, Result, skip_damage};
use crate::filters::flate_encode;
use crate::font::{Font, StandardFont};
use crate::forms::FieldTree;
use crate::forms::flatten::prune_field_tree;
use crate::geometry::{Bounds, Matrix, number};
use crate::limits::Limit;
use crate::map::CosSet;
use crate::object::{Dict, ObjRef, Object, PdfString};
use crate::output::Layout;
use crate::overlay::{Node, Overlay, Rewrite, Stream};
use crate::page_edit::{PageEdit, content_refs, join_content};
use crate::pages::{Page, PageTree};
use crate::pdfx::StandardClaims;
use crate::stream::{self, Codec};
use pattern::Pattern;
use rewrite::{Redactor, encoded};
use structure::{Removed, redact_structure};
use uses::{Uses, is_content};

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
    /// Also removes each comment and each other part that can hold text from
    /// the JPEG and JPEG 2000 images. The ICC profile of a JPEG image goes too,
    /// because the image dictionary has the color space. The ICC profile of a
    /// JPEG 2000 image stays when it does not hold the text.
    pub image_metadata: bool,
    /// Also removes the document information, and replaces each XMP packet with
    /// one that has no property. The packet of the document keeps its PDF/A claim. An
    /// attached file stays.
    pub strip_metadata: bool,
}

impl Default for RedactOptions {
    /// Returns black boxes with no label, and the removal of the text from
    /// the XMP metadata. The images keep their metadata.
    fn default() -> Self {
        RedactOptions {
            fill: Some([0.0; 3]),
            label: None,
            metadata: true,
            image_metadata: false,
            strip_metadata: false,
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
    let decoded = doc.decode_counted(None, &|limits| {
        stream::decode_data(&source, 0, data.len() as u64, &steps, limits)
    });
    Ok(readable(decoded)?.map(|data| (data, codec)))
}

/// Gives `None` for an error of the data, and the error for a stop of the
/// read or the document budget.
#[inline(never)]
pub(crate) fn readable<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) => match *error {
            CosError::Cancelled
            | CosError::Timeout
            | CosError::Io(_)
            | CosError::Limit(Limit::TotalDecodedLen) => Err(error),
            _ => Ok(None),
        },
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
/// image, from the boxes and the comments of a JPEG 2000 image, and from the
/// comments of a character map. In a JPEG 2000 image, sRGB or a gray color space
/// replaces an ICC profile that holds the text. Each other profile, such as
/// a CMYK profile, keeps its colors and loses its texts. A date, a language and an
/// XMP property with a fixed syntax go as a whole. The redaction empties the
/// `name` table of a font file and each other stream that holds the text. A
/// name that holds the text gets a new name, except a word of the PDF syntax,
/// a name of one or two characters, the name of a glyph and the name of an
/// encoding. A region target removes each glyph, path, image, shading and
/// annotation that the rectangle overlaps. A page with a removed area gets a
/// box of [`RedactOptions::fill`], which is an artifact, and the page
/// thumbnail goes.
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
) -> CosResult<RedactStats> {
    let PageTree { pages, nodes } = doc.page_tree(doc.limits())?;
    let mut patterns = Vec::new();
    let mut regions: Vec<Vec<Bounds>> = vec![Vec::new(); pages.len()];
    for target in targets {
        match target {
            RedactTarget::Region { page, rect } => {
                if !(1..=pages.len()).contains(page) {
                    return Err(CosError::Page {
                        number: *page,
                        reason: cold!("the document has no page with this number"),
                    });
                }
                regions[page - 1].push(Bounds::of_rect(*rect));
            }
            RedactTarget::Text { text, ignore_case } => {
                patterns.push(Pattern::new(text, *ignore_case).ok_or_else(|| {
                    Fault::invalid(cold!(
                        "a text target has no character other than whitespace"
                    ))
                })?)
            }
        }
    }
    if let Some(fill) = options.fill
        && !fill.iter().all(|part| (0.0..=1.0).contains(part))
    {
        return Err(CosError::Invalid(cold!(
            "a fill component is not a number from 0 to 1"
        )));
    }
    let label = match options.label.as_deref().filter(|label| !label.is_empty()) {
        Some(label) => Some(
            Font::standard(StandardFont::Helvetica)
                .encode(label)
                .ok_or_else(|| {
                    Fault::invalid(cold!("Helvetica has no glyph for a character of the label"))
                })?,
        ),
        None => None,
    };
    let mut overlay = Overlay::new(doc);
    let tree = FieldTree::read(&overlay)?;
    let mut run = Run {
        redactor: Redactor::new(&patterns, options.image_metadata, doc.limits()),
        patterns: &patterns,
        options,
        label,
        removed: CosSet::new(),
        stats: RedactStats::default(),
    };
    if !patterns.is_empty() {
        run.redactor.names.read(&overlay)?;
    }
    for (index, page) in pages.iter().enumerate() {
        run.page(&mut overlay, page, index + 1, &regions[index])?;
    }
    for node in nodes.iter() {
        if let Some(mut dict) = overlay.dict(Some(&Object::Ref(node.r)))?
            && dict.remove(b"Resources").is_some()
        {
            overlay.set_object(node.r, Object::Dict(dict));
        }
    }
    if let Some(tree) = &tree {
        let mut widgets: Vec<ObjRef> = run
            .removed
            .iter()
            .copied()
            .filter(|r| tree.parents.contains_key(r))
            .gather();
        if !widgets.is_empty() {
            widgets.sort_cold();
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
    if !patterns.is_empty() || options.image_metadata || options.strip_metadata {
        run.sweep(&mut overlay)?;
    }
    let rewrite = Rewrite {
        layout: Layout::Plain,
        redirects: Vec::new(),
        keep_id: false,
    };
    overlay.write_rewrite(&rewrite, out)?;
    let found = run.redactor.stats;
    Ok(RedactStats {
        glyphs: found.glyphs,
        images: found.images,
        paths: found.paths,
        shadings: found.shadings,
        strings: found.strings + run.stats.strings + run.redactor.names.cleaned,
        unchecked: found.unchecked + run.stats.unchecked,
        ..run.stats
    })
}

struct Run<'r> {
    redactor: Redactor<'r>,
    patterns: &'r [Pattern],
    options: &'r RedactOptions,
    label: Option<Vec<u8>>,
    removed: CosSet<ObjRef>,
    stats: RedactStats,
}

impl Run<'_> {
    #[inline(never)]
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
            dict.set("Resources", inherited.clone());
        }
        let refuse = || {
            Fault::from(CosError::Page {
                number,
                reason: cold!("a content stream of the page cannot be decoded"),
            })
        };
        let mut data = Vec::new();
        for r in content_refs(overlay, dict.get(b"Contents"))? {
            let (_, stream) = overlay.stream(Some(&Object::Ref(r)))?.ok_or_else(refuse)?;
            let part = skip_damage(overlay.decode(&stream))?.ok_or_else(refuse)?;
            join_content(&mut data, &part, overlay.limits())?;
        }
        let (items, unused) =
            skip_damage(content::parse_all(&data, overlay.limits()))?.ok_or_else(refuse)?;
        let stale = self.redactor.is_stale(&data, &unused)?;
        let resources = overlay.dict(dict.get(b"Resources"))?.unwrap_or_default();
        let mut outcome =
            self.redactor
                .redact(overlay, items, resources, Matrix::IDENTITY, regions)?;
        let renamed = self.redactor.names.clean_items(&mut outcome.items)?;
        if outcome.changed || stale || renamed || !regions.is_empty() {
            let r = overlay.add(Node::Stream(encoded(Dict::new(), &outcome.items)?))?;
            self.redactor.redacted.insert(r);
            dict.set("Contents", Object::Ref(r));
            dict.set("Resources", Object::Dict(outcome.resources));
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

    #[inline(never)]
    fn redact_appearances(&mut self, overlay: &mut Overlay<'_, '_>, dict: &Dict) -> Result<()> {
        if self.patterns.is_empty() && !self.options.image_metadata {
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
                        streams.put_all(state.as_reference());
                    }
                }
            }
            for r in streams {
                if self.redactor.redacted.insert(r) {
                    self.redactor.appearance(overlay, r, &Dict::new())?;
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

    #[inline(never)]
    fn sweep(&mut self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        if self.options.strip_metadata {
            overlay.set_info(None);
        }
        if let Some(info @ Object::Dict(_)) = overlay.info().cloned()
            && let Some(clean) = self.redactor.names.clean(&info)?
        {
            overlay.set_info(Some(clean));
        }
        self.rename_destinations(overlay)?;
        self.redact_undrawn_content(overlay)?;
        let reachable = overlay.reachable()?;
        let uses = Uses::read(overlay, &reachable)?;
        for r in reachable {
            overlay.limits().check()?;
            match overlay.get(r)? {
                Node::Object(object) => {
                    if let Some(clean) = self.redactor.names.clean(&object)? {
                        overlay.set_object(r, clean);
                    }
                }
                Node::Stream(mut stream) => {
                    let mut changed = false;
                    if let Some(clean) = self.redactor.names.clean_dict(&stream.dict)? {
                        stream.dict = clean;
                        changed = true;
                    }
                    let clean = if uses.programs.contains(&r) {
                        self.scrub_program(overlay, &stream)?
                    } else if self.redactor.redacted.contains(&r) {
                        None
                    } else {
                        self.scrub_stream(overlay, r, &stream, &uses)?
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
    #[inline(never)]
    fn rename_destinations(&mut self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        let root = overlay.root()?;
        let catalog = overlay.dict_at(root)?;
        if let Some(dests) = overlay.dict(catalog.get(b"Dests"))? {
            let renamed = self.redactor.names.rename_destinations(&dests)?;
            if renamed != dests {
                overlay.set_entry(root, "Dests", Object::Dict(renamed))?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn redact_undrawn_content(&mut self, overlay: &mut Overlay<'_, '_>) -> Result<()> {
        let reachable = overlay.reachable()?;
        let glyphs = Uses::read(overlay, &reachable)?.glyphs;
        for r in reachable {
            if self.redactor.walked.contains(&r) || self.redactor.redacted.contains(&r) {
                continue;
            }
            let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))? else {
                continue;
            };
            let resources = glyphs.get(&r);
            if resources.is_none() && !is_content(&stream.dict) {
                continue;
            }
            let Some((data, codec)) = skip_damage(overlay.decode_to_codec(&stream))? else {
                continue;
            };
            if !codec.is_empty() {
                continue;
            }
            match skip_damage(content::parse(&data, overlay.limits()))? {
                Some(_) => {
                    self.redactor.redacted.insert(r);
                    let none = Dict::new();
                    self.redactor
                        .appearance(overlay, r, resources.unwrap_or(&none))?;
                }
                None => {
                    let hides_text = !self.patterns.is_empty()
                        && (self.redactor.holds_pattern(&data)
                            || content::shows_text(&data, overlay.limits())?);
                    self.stats.unchecked += u64::from(hides_text);
                }
            }
        }
        Ok(())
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
        dict.insert_name("Filter", "FlateDecode");
        Ok(Some(Stream::owned(dict, flate_encode(&clean)?)))
    }

    #[inline(never)]
    fn scrub_stream(
        &mut self,
        overlay: &Overlay<'_, '_>,
        r: ObjRef,
        stream: &Stream,
        uses: &Uses,
    ) -> Result<Option<Stream>> {
        let decoded = skip_damage(overlay.decode_to_codec(stream))?;
        let data = decoded.as_ref().map_or(&[][..], |(data, _)| data);
        let is_packet = uses.is_packet(r, &stream.dict, data);
        if is_packet && self.options.strip_metadata && !uses.files.contains(&r) {
            self.stats.streams += 1;
            return self.stripped_packet(overlay, r).map(Some);
        }
        let Some((data, codec)) = decoded else {
            self.stats.unchecked += 1;
            return Ok(None);
        };
        if !codec.is_empty() {
            return Ok(self.scrub_image(&stream.dict, &data, &codec));
        }
        let mut dict = without_filters(&stream.dict);
        if is_packet {
            let clean = match self.options.metadata {
                true => packet::scrub(self.patterns, &data, overlay.limits())?,
                false => None,
            };
            self.stats.streams += u64::from(clean.is_some());
            return Ok(clean.map(|clean| Stream::owned(dict, clean)));
        }
        let held = self.redactor.holds_pattern(&data);
        if uses.maps.contains(&r) {
            let clean = cmap_text::scrub(self.patterns, &data);
            if clean.is_none() && !held {
                return Ok(None);
            }
            self.stats.streams += u64::from(clean.is_some());
            dict.insert_name("Filter", "FlateDecode");
            let data = flate_encode(&clean.unwrap_or(data))?;
            return Ok(Some(Stream::owned(dict, data)));
        }
        if !held {
            return Ok(None);
        }
        self.stats.streams += 1;
        // A calculator function can hold text only in a comment (ISO
        // 32000-1, 7.10.5).
        let mut clean = Vec::new();
        if dict.get_int(b"FunctionType") == Some(4) {
            for line in data.split_inclusive(|byte| matches!(byte, b'\r' | b'\n')) {
                let code = line.iter().take_while(|&&byte| byte != b'%').count();
                clean.extend_from_slice(&line[..code]);
                clean.push(b'\n');
            }
        }
        if self.redactor.holds_pattern(&clean) {
            clean.clear();
        }
        Ok(Some(Stream::owned(dict, clean)))
    }

    #[inline(never)]
    fn stripped_packet(&self, overlay: &Overlay<'_, '_>, r: ObjRef) -> Result<Stream> {
        let catalog = overlay.dict_at(overlay.root()?)?;
        let main = overlay.stream(catalog.get(b"Metadata"))?;
        let claims = match main {
            Some((main, _)) if main == r => StandardClaims::of(overlay.doc())?,
            _ => StandardClaims::default(),
        };
        let packet = claims.packet_or_empty().into_bytes();
        let clean = packet::scrub(self.patterns, &packet, overlay.limits())?;
        let mut dict = Dict::new();
        dict.insert_name("Type", "Metadata");
        dict.insert_name("Subtype", "XML");
        Ok(Stream::owned(dict, clean.unwrap_or(packet)))
    }

    fn scrub_image(&mut self, dict: &Dict, data: &[u8], codec: &Codec) -> Option<Stream> {
        let holds = |data: &[u8]| self.redactor.holds_pattern(data);
        let format = image::format(codec);
        let clean = match format {
            Some(format) => format.without(data, self.options.image_metadata, &holds),
            None => Some(data.to_vec()),
        };
        let is_clean = match &clean {
            Some(clean) => !image::holds(clean, format, &holds),
            None => !self.options.image_metadata && !holds(data),
        };
        if !is_clean {
            self.stats.unchecked += 1;
            return None;
        }
        let clean = clean.filter(|clean| clean != data)?;
        self.stats.streams += 1;
        Some(Stream::owned(image::with_codec(dict, codec), clean))
    }
}

fn without_filters(dict: &Dict) -> Dict {
    let mut dict = dict.clone();
    for key in [&b"Filter"[..], b"DecodeParms", b"Length", b"DL"] {
        dict.remove(key);
    }
    dict
}
