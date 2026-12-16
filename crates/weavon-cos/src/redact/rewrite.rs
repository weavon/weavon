//! The second pass over a content stream: the operations without the
//! redacted glyphs, paths and images.

use std::collections::{BTreeSet, HashMap};

use crate::content::{self, Item};
use crate::error::{CosError, Result, skip_damage};
use crate::filters::flate_encode;
use crate::geometry::{Bounds, Matrix, number};
use crate::limits::Limit;
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::overlay::{Node, Overlay, Stream};
use crate::redact::RedactStats;
use crate::redact::pattern::{self, Pattern};
use crate::redact::walk::{Fonts, Glyph, Mark, reading_order, walk};
use crate::text;

/// The redacted content of one content stream.
pub(crate) struct Outcome {
    pub(crate) items: Vec<Item>,
    pub(crate) resources: Dict,
    pub(crate) changed: bool,
    /// The boxes of the removed text on the page.
    pub(crate) boxes: Vec<Bounds>,
}

/// What a form XObject becomes after the redaction of its content.
#[derive(Clone)]
enum FormResult {
    Same,
    Changed(ObjRef, Vec<Bounds>),
    /// A form that names itself cannot be drawn, so its `Do` goes.
    Drop,
}

pub(crate) struct Redactor<'p> {
    patterns: &'p [Pattern],
    fonts: Fonts,
    forms: HashMap<(ObjRef, [i64; 6]), FormResult>,
    stack: Vec<ObjRef>,
    pub(crate) stats: RedactStats,
}

/// The operators that build, clip or paint a path (ISO 32000-1, Table 59
/// and Table 60).
const PATH_OPERATORS: [&[u8]; 19] = [
    b"m", b"l", b"c", b"v", b"y", b"h", b"re", b"W", b"W*", b"S", b"s", b"f", b"F", b"f*", b"B",
    b"B*", b"b", b"b*", b"n",
];

impl<'p> Redactor<'p> {
    pub(crate) fn new(patterns: &'p [Pattern]) -> Self {
        Redactor {
            patterns,
            fonts: Fonts::default(),
            forms: HashMap::new(),
            stack: Vec::new(),
            stats: RedactStats::default(),
        }
    }

    /// Forgets the forms of the last page, whose regions were other ones.
    pub(crate) fn next_page(&mut self) {
        self.forms.clear();
    }

    /// Redacts `items`, which use `resources`, with the matrix `ctm` from
    /// their space to the page. Text that a pattern matches and each glyph,
    /// path and image that a region overlaps go.
    pub(crate) fn redact(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        items: Vec<Item>,
        mut resources: Dict,
        ctm: Matrix,
        regions: &[Bounds],
    ) -> Result<Outcome> {
        let found = walk(overlay, &items, &resources, ctm, &mut self.fonts)?;
        let removed = self.removed_glyphs(&found.glyphs, regions);
        let in_region = |bounds: &Bounds| {
            !bounds.is_finite() || regions.iter().any(|region| region.overlaps(*bounds))
        };
        let mut drop = BTreeSet::new();
        let mut replace: HashMap<usize, Vec<Item>> = HashMap::new();
        let mut boxes = Vec::new();
        for (&index, mark) in &found.marks {
            match mark {
                Mark::Path {
                    first,
                    bounds,
                    clip,
                } if !regions.is_empty() && in_region(bounds) => {
                    self.stats.paths += 1;
                    if *clip {
                        replace.insert(index, vec![Item::op(b"n", Vec::new())]);
                    } else {
                        let path = (*first..=index).filter(|&at| is_path_op(&items[at]));
                        drop.extend(path);
                    }
                }
                Mark::Image(bounds) if !regions.is_empty() && in_region(bounds) => {
                    self.stats.images += 1;
                    drop.insert(index);
                }
                Mark::Form { name, r, ctm } => {
                    match self.form(overlay, *r, *ctm, &resources, regions)? {
                        FormResult::Same => {}
                        FormResult::Drop => {
                            drop.insert(index);
                        }
                        FormResult::Changed(copy, form_boxes) => {
                            let fresh = fresh_name(overlay, &resources, name)?;
                            let mut xobjects =
                                overlay.dict(resources.get(b"XObject"))?.unwrap_or_default();
                            xobjects.insert(fresh.clone(), Object::Ref(copy));
                            resources.insert("XObject", Object::Dict(xobjects));
                            replace.insert(index, vec![Item::op(b"Do", vec![Object::Name(fresh)])]);
                            boxes.extend(form_boxes);
                        }
                    }
                }
                Mark::Marked(glyphs) => {
                    let lost = removed[glyphs.clone()].iter().any(|&gone| gone);
                    if let Some(item) = self.marked_content(&items[index], lost) {
                        replace.insert(index, vec![item]);
                    }
                }
                _ => {}
            }
        }
        let mut start = 0;
        while start < found.glyphs.len() {
            let item = found.glyphs[start].item;
            let end = start
                + found.glyphs[start..]
                    .iter()
                    .take_while(|glyph| glyph.item == item)
                    .count();
            let gone = &removed[start..end];
            if gone.iter().any(|&gone| gone) {
                self.stats.glyphs += gone.iter().filter(|&&gone| gone).count() as u64;
                let glyphs = &found.glyphs[start..end];
                let cover = glyphs
                    .iter()
                    .zip(gone)
                    .filter(|(_, gone)| **gone)
                    .map(|(glyph, _)| glyph.bounds)
                    .filter(|bounds| bounds.is_finite())
                    .reduce(Bounds::union);
                boxes.extend(cover);
                replace.insert(item, text_items(&items[item], glyphs, gone));
            }
            start = end;
        }
        let changed = !drop.is_empty() || !replace.is_empty();
        let mut out = Vec::with_capacity(items.len());
        for (index, item) in items.into_iter().enumerate() {
            if drop.contains(&index) {
                continue;
            }
            match replace.remove(&index) {
                Some(new) => out.extend(new),
                None => out.push(item),
            }
        }
        Ok(Outcome {
            items: out,
            resources,
            changed,
            boxes,
        })
    }

    fn removed_glyphs(&self, glyphs: &[Glyph], regions: &[Bounds]) -> Vec<bool> {
        let mut removed: Vec<bool> = glyphs
            .iter()
            .map(|glyph| {
                !regions.is_empty()
                    && (!glyph.bounds.is_finite()
                        || regions.iter().any(|region| region.overlaps(glyph.bounds)))
            })
            .collect();
        if self.patterns.is_empty() {
            return removed;
        }
        for range in pattern::find(
            self.patterns,
            glyphs.iter().map(|glyph| glyph.text.as_str()),
        ) {
            removed[range].fill(true);
        }
        let order = reading_order(glyphs);
        let texts = order.iter().map(|&at| glyphs[at].text.as_str());
        for range in pattern::find(self.patterns, texts) {
            for &at in &order[range] {
                removed[at] = true;
            }
        }
        removed
    }

    /// Returns the `BDC` operation without the replacement text of its span
    /// when glyphs of the span went, or when its text matches a pattern
    /// (ISO 32000-1, 14.9.3 and 14.9.4).
    fn marked_content(&mut self, item: &Item, lost: bool) -> Option<Item> {
        let Item::Op { operands, operator } = item else {
            return None;
        };
        let Some(Object::Dict(properties)) = operands.get(1) else {
            return None;
        };
        let mut kept = properties.clone();
        for key in [&b"ActualText"[..], b"Alt", b"E"] {
            let Some(Object::String(value)) = properties.get(key) else {
                continue;
            };
            if lost || pattern::scrub(self.patterns, &text::decode(&value.bytes)).is_some() {
                kept.remove(key);
                self.stats.strings += 1;
            }
        }
        (kept != *properties)
            .then(|| Item::op(operator, vec![operands[0].clone(), Object::Dict(kept)]))
    }

    /// Redacts a form XObject, and returns its redacted copy. The copy
    /// leaves the source form for its other uses, whose matrix or regions
    /// differ.
    fn form(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        r: ObjRef,
        ctm: Matrix,
        parent_resources: &Dict,
        regions: &[Bounds],
    ) -> Result<FormResult> {
        let key = (r, ctm.0.map(|value| (value * 1000.0).round() as i64));
        if let Some(found) = self.forms.get(&key) {
            return Ok(found.clone());
        }
        if self.stack.contains(&r) {
            return Ok(FormResult::Drop);
        }
        if self.stack.len() >= overlay.limits().max_depth {
            return Err(CosError::Limit(Limit::Depth));
        }
        let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))? else {
            return Ok(FormResult::Same);
        };
        let Some(data) = skip_damage(overlay.decode(&stream))? else {
            return Ok(FormResult::Same);
        };
        let items = content::parse(&data, overlay.limits())?;
        let own = overlay.dict(stream.dict.get(b"Resources"))?;
        let resources = own.clone().unwrap_or_else(|| parent_resources.clone());
        self.stack.push(r);
        let outcome = self.redact(overlay, items, resources, ctm, regions);
        self.stack.pop();
        let outcome = outcome?;
        let result = if outcome.changed {
            let mut dict = stream.dict.clone();
            if own.is_some() || outcome.resources != *parent_resources {
                dict.insert("Resources", Object::Dict(outcome.resources));
            }
            let copy = overlay.add(Node::Stream(encoded(dict, &outcome.items)?))?;
            FormResult::Changed(copy, outcome.boxes)
        } else {
            FormResult::Same
        };
        self.forms.insert(key, result.clone());
        Ok(result)
    }

    /// Redacts an appearance stream of an annotation in place. The text of
    /// an appearance does not depend on its place, so each user of the
    /// stream takes the redacted text.
    pub(crate) fn appearance(&mut self, overlay: &mut Overlay<'_, '_>, r: ObjRef) -> Result<()> {
        if let FormResult::Changed(copy, _) =
            self.form(overlay, r, Matrix::IDENTITY, &Dict::new(), &[])?
        {
            let node = overlay.get(copy)?;
            overlay.set(r, node);
        }
        Ok(())
    }
}

/// Returns a stream of `items` with Flate data and the other entries of
/// `dict`.
pub(crate) fn encoded(mut dict: Dict, items: &[Item]) -> Result<Stream> {
    let mut data = Vec::new();
    content::write(items, &mut data);
    for key in [&b"Filter"[..], b"DecodeParms", b"Length", b"DL"] {
        dict.remove(key);
    }
    dict.insert("Filter", Object::Name(Name::from("FlateDecode")));
    Ok(Stream::owned(dict, flate_encode(&data)?))
}

fn is_path_op(item: &Item) -> bool {
    matches!(item, Item::Op { operator, .. } if PATH_OPERATORS.contains(&operator.as_slice()))
}

/// Returns a name for a redacted copy of the form `name` that the
/// resources do not use.
fn fresh_name(overlay: &Overlay<'_, '_>, resources: &Dict, name: &Name) -> Result<Name> {
    let xobjects = overlay.dict(resources.get(b"XObject"))?.unwrap_or_default();
    let base = String::from_utf8_lossy(name.as_bytes()).into_owned();
    Ok((0usize..)
        .map(|index| Name::from(format!("{base}R{index}").as_str()))
        .find(|candidate| xobjects.get(candidate.as_bytes()).is_none())
        .unwrap_or_else(|| name.clone()))
}

/// Returns the operations that show the glyphs of a text operation that
/// are not gone. A gone glyph becomes a `TJ` number with its advance, so
/// the next glyphs keep their places.
fn text_items(item: &Item, glyphs: &[Glyph], gone: &[bool]) -> Vec<Item> {
    let Item::Op { operands, operator } = item else {
        return vec![item.clone()];
    };
    let array = |part: usize, string: &PdfString, out: &mut Vec<Object>| {
        let mut run = Vec::new();
        for (glyph, &gone) in glyphs
            .iter()
            .zip(gone)
            .filter(|(glyph, _)| glyph.part == part)
        {
            if gone {
                if !run.is_empty() {
                    out.push(Object::String(PdfString {
                        bytes: std::mem::take(&mut run),
                        form: string.form,
                    }));
                }
                out.push(number(glyph.adjust));
            } else {
                run.extend_from_slice(&string.bytes[glyph.bytes.clone()]);
            }
        }
        if !run.is_empty() {
            out.push(Object::String(PdfString {
                bytes: run,
                form: string.form,
            }));
        }
    };
    let mut parts = Vec::new();
    let mut before = Vec::new();
    match (operator.as_slice(), operands.as_slice()) {
        (b"TJ", [Object::Array(elements)]) => {
            for (part, element) in elements.iter().enumerate() {
                match element {
                    Object::String(string) => array(part, string, &mut parts),
                    other => parts.push(other.clone()),
                }
            }
        }
        (b"Tj", [Object::String(string)]) => array(0, string, &mut parts),
        (b"'", [Object::String(string)]) => {
            before.push(Item::op(b"T*", Vec::new()));
            array(0, string, &mut parts);
        }
        (b"\"", [word, char_spacing, Object::String(string)]) => {
            before.push(Item::op(b"Tw", vec![word.clone()]));
            before.push(Item::op(b"Tc", vec![char_spacing.clone()]));
            before.push(Item::op(b"T*", Vec::new()));
            array(2, string, &mut parts);
        }
        _ => return vec![item.clone()],
    }
    before.push(Item::op(b"TJ", vec![Object::Array(parts)]));
    before
}
