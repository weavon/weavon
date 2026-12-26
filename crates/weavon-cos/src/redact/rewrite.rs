use std::rc::Rc;

use weavon_core::SortCold as _;

use crate::content::{self, Item, Unused};
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::filters::flate_encode;
use crate::geometry::{Bounds, Matrix, number};
use crate::limits::{CosLimits, FormWork, Limit};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::overlay::{Node, Overlay, Stream};
use crate::redact::names::Names;
use crate::redact::pattern::{self, Pattern};
use crate::redact::structure::{Span, TEXT_KEYS};
use crate::redact::walk::{
    Fonts, Glyph, Mark, TileSpan, TilingPattern, line_end_hyphens, reading_order, walk,
};
use crate::redact::{RedactStats, image, inline_image};
use crate::serialize::{write_dict, write_object};
use crate::syntax::is_one_of;
use crate::text;

pub(crate) struct Outcome {
    pub(crate) items: Vec<Item>,
    pub(crate) resources: Dict,
    pub(crate) changed: bool,
    pub(crate) boxes: Vec<Bounds>,
    invoked: Invoked,
    pruned_patterns: CosSet<Name>,
}

#[derive(Clone)]
enum Invoked {
    Names(CosSet<(&'static [u8], Name)>),
    Any,
}

impl Invoked {
    fn none() -> Invoked {
        Invoked::Names(CosSet::new())
    }

    fn extend(&mut self, other: &Invoked) {
        match other {
            Invoked::Names(names) => {
                if let Invoked::Names(mine) = self {
                    mine.extend(names.iter().cloned());
                }
            }
            Invoked::Any => *self = Invoked::Any,
        }
    }
}

/// A property list of marked content that lost its content.
enum Stripped {
    /// The `BDC` operation with the new property list in the content.
    Inline(Item),
    /// The new property list of a name in `/Properties`.
    Named(Name, Dict),
}

#[derive(Clone)]
enum FormResult {
    Same {
        inherits: Invoked,
    },
    Changed {
        copy: ObjRef,
        boxes: Vec<Bounds>,
        inherits: Invoked,
        pruned_patterns: CosSet<Name>,
    },
    Cycle,
}

/// A form, its matrix to the page rounded to thousandths, and the
/// resources that it inherits when it has none of its own.
type FormKey = (ObjRef, [i64; 6], Option<Vec<u8>>);

struct FormSource {
    dict: Dict,
    own: Option<Dict>,
    data: Option<Vec<u8>>,
}

pub(crate) struct Redactor<'p> {
    patterns: &'p [Pattern],
    strips_images: bool,
    fonts: Fonts,
    forms: CosMap<FormKey, (FormResult, FormWork)>,
    sources: CosMap<ObjRef, Option<Rc<FormSource>>>,
    stack: Vec<ObjRef>,
    page: Option<ObjRef>,
    work: FormWork,
    pub(crate) names: Names<'p>,
    pub(crate) stats: RedactStats,
    pub(crate) redacted: CosSet<ObjRef>,
    pub(crate) walked: CosSet<ObjRef>,
    pub(crate) lost: CosSet<Span>,
    pub(crate) copies: CosMap<ObjRef, ObjRef>,
}

/// The operators that build, clip or paint a path (ISO 32000-1, Table 59
/// and Table 60).
const PATH_OPERATORS: &str = "m l c v y h re W W* S s f F f* B B* b b* n";

impl<'p> Redactor<'p> {
    pub(crate) fn new(patterns: &'p [Pattern], strips_images: bool, limits: &'p CosLimits) -> Self {
        Redactor {
            patterns,
            strips_images,
            fonts: Fonts::default(),
            forms: CosMap::new(),
            sources: CosMap::new(),
            stack: Vec::new(),
            page: None,
            work: FormWork::default(),
            names: Names::new(patterns, limits),
            stats: RedactStats::default(),
            redacted: CosSet::new(),
            walked: CosSet::new(),
            lost: CosSet::new(),
            copies: CosMap::new(),
        }
    }

    pub(crate) fn next_page(&mut self, page: ObjRef) {
        self.forms.clear();
        self.sources.clear();
        self.page = Some(page);
        self.work = FormWork::default();
    }

    pub(crate) fn holds_pattern(&self, data: &[u8]) -> bool {
        self.patterns
            .iter()
            .any(|pattern| pattern::in_bytes(pattern, data))
    }

    /// Returns `true` when the bytes or an unused operand hold a match.
    pub(crate) fn is_stale(&mut self, data: &[u8], unused: &Unused) -> Result<bool> {
        if self.holds_pattern(data) {
            return Ok(true);
        }
        for operand in &unused.operands {
            if self.names.clean(operand)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn redact(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        mut items: Vec<Item>,
        mut resources: Dict,
        ctm: Matrix,
        regions: &[Bounds],
    ) -> Result<Outcome> {
        if !self.stack.is_empty() {
            overlay
                .limits()
                .run_forms(&mut self.work, items.len() as u64, 0)?;
        }
        let (held, is_stripped) = self.inline_images(&mut items, overlay.doc())?;
        let found = walk(overlay, &items, &resources, ctm, &mut self.fonts)?;
        if !self.stack.is_empty() {
            overlay
                .limits()
                .run_forms(&mut self.work, 0, found.glyphs.len() as u64)?;
        }
        let removed = self.removed_glyphs(&found.glyphs, regions);
        let in_region = |bounds: &Bounds| {
            !bounds.is_finite() || regions.iter().any(|region| region.overlaps(*bounds))
        };
        let mut drop = CosSet::new();
        let mut replace: CosMap<usize, Vec<Item>> = CosMap::new();
        let mut boxes = Vec::new();
        let mut invoked = Invoked::none();
        let mut properties_changed = false;
        let mut dropped_pattern_paints: Vec<(Name, Bounds)> = Vec::new();
        let mut dropped_from_forms: CosSet<Name> = CosSet::new();
        let mut kept_patterns: CosSet<Name> = CosSet::new();
        for index in held {
            self.stats.images += 1;
            drop.insert(index);
            if let Ok(pos) = found.marks.binary_search_by_key(&index, |&(i, _)| i)
                && let Mark::Image(bounds) = &found.marks[pos].1
            {
                boxes.push(*bounds);
            }
        }
        for &(index, ref mark) in &found.marks {
            match mark {
                Mark::Path {
                    first,
                    bounds,
                    clip,
                    fill_pattern,
                    stroke_pattern,
                } if !regions.is_empty() && in_region(bounds) => {
                    self.stats.paths += 1;
                    for name in [fill_pattern, stroke_pattern].into_iter().flatten() {
                        dropped_pattern_paints.push((name.clone(), *bounds));
                    }
                    if *clip {
                        replace.insert(index, vec![Item::op(b"n", Vec::new())]);
                    } else {
                        let path = (*first..=index).filter(|&at| is_path_op(&items[at]));
                        drop.extend(path);
                    }
                }
                Mark::Path {
                    fill_pattern,
                    stroke_pattern,
                    ..
                } => {
                    for name in [fill_pattern, stroke_pattern].into_iter().flatten() {
                        kept_patterns.insert(name.clone());
                    }
                }
                Mark::PatternPaint {
                    name,
                    bounds,
                    glyphs,
                } => {
                    let any_removed = removed[glyphs.clone()].contains(&true);
                    let any_kept = removed[glyphs.clone()].contains(&false);
                    if !regions.is_empty() && any_removed {
                        dropped_pattern_paints.push((name.clone(), *bounds));
                    }
                    if any_kept {
                        kept_patterns.insert(name.clone());
                    }
                }
                Mark::Image(bounds) if !regions.is_empty() && in_region(bounds) => {
                    self.stats.images += 1;
                    drop.insert(index);
                }
                Mark::Shading { clip } if !regions.is_empty() && in_region(clip) => {
                    self.stats.shadings += 1;
                    drop.insert(index);
                }
                Mark::Form { name, r, ctm } => {
                    match self.redacted_form(overlay, *r, *ctm, &resources, regions)? {
                        FormResult::Same { inherits } => invoked.extend(&inherits),
                        FormResult::Cycle => {
                            drop.insert(index);
                        }
                        FormResult::Changed {
                            copy,
                            boxes: form_boxes,
                            inherits,
                            pruned_patterns,
                        } => {
                            let fresh = fresh_name(overlay, &resources, name)?;
                            let mut xobjects =
                                overlay.dict(resources.get(b"XObject"))?.unwrap_or_default();
                            xobjects.insert(fresh.clone(), Object::Ref(copy));
                            resources.insert("XObject", Object::Dict(xobjects));
                            replace.insert(index, vec![Item::op(b"Do", vec![Object::Name(fresh)])]);
                            boxes.extend(form_boxes);
                            invoked.extend(&inherits);
                            dropped_from_forms.extend(pruned_patterns.iter().cloned());
                        }
                    }
                }
                _ => {}
            }
        }
        let mut gone: Vec<usize> = drop.iter().chain(replace.keys()).copied().collect();
        gone.sort_cold();
        gone.dedup();
        for &(index, ref mark) in &found.marks {
            let Mark::Marked {
                glyphs,
                items: held,
                ..
            } = mark
            else {
                continue;
            };
            let pos = gone.partition_point(|&i| i < held.start);
            let lost = removed[glyphs.clone()].contains(&true)
                || gone.get(pos).is_some_and(|&i| i < held.end);
            match self.marked_content(overlay, &items[index], lost, &resources)? {
                Some(Stripped::Inline(item)) => {
                    replace.insert(index, vec![item]);
                }
                Some(Stripped::Named(name, kept)) => {
                    let mut named = overlay
                        .dict(resources.get(b"Properties"))?
                        .unwrap_or_default();
                    named.insert(name, Object::Dict(kept));
                    resources.insert("Properties", Object::Dict(named));
                    properties_changed = true;
                }
                None => {}
            }
        }
        self.replace_removed_glyphs(&items, &found.glyphs, &removed, &mut replace, &mut boxes);
        let mut changed =
            is_stripped || !drop.is_empty() || !replace.is_empty() || properties_changed;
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
        if let Invoked::Names(names) = &mut invoked {
            for name in kept_patterns.iter() {
                names.insert((&b"Pattern"[..], name.clone()));
            }
            for item in &out {
                if let Item::Op { operator, operands } = item
                    && let Some(Object::Name(name)) = operands.first()
                {
                    match operator.as_slice() {
                        b"Do" => names.insert((&b"XObject"[..], name.clone())),
                        b"sh" => names.insert((&b"Shading"[..], name.clone())),
                        _ => continue,
                    };
                }
            }
        }
        let (pattern_changed, pruned_patterns) = self.settle_patterns(
            overlay,
            &mut out,
            &mut resources,
            (&invoked, &mut kept_patterns),
            (&dropped_pattern_paints, dropped_from_forms),
            (ctm, regions),
        )?;
        changed |= pattern_changed;
        prune(overlay, &mut resources, &invoked)?;
        Ok(Outcome {
            items: out,
            resources,
            changed,
            boxes,
            invoked,
            pruned_patterns,
        })
    }

    fn replace_removed_glyphs(
        &mut self,
        items: &[Item],
        glyphs: &[Glyph],
        removed: &[bool],
        replace: &mut CosMap<usize, Vec<Item>>,
        boxes: &mut Vec<Bounds>,
    ) {
        let mut start = 0;
        while start < glyphs.len() {
            let item = glyphs[start].item;
            let end = start
                + glyphs[start..]
                    .iter()
                    .take_while(|glyph| glyph.item == item)
                    .count();
            let gone = &removed[start..end];
            if gone.iter().any(|&gone| gone) {
                self.stats.glyphs += gone.iter().filter(|&&gone| gone).count() as u64;
                let slice = &glyphs[start..end];
                let cover = slice
                    .iter()
                    .zip(gone)
                    .filter(|(_, gone)| **gone)
                    .map(|(glyph, _)| glyph.bounds)
                    .filter(|bounds| bounds.is_finite())
                    .reduce(Bounds::union);
                boxes.extend(cover);
                replace.insert(item, text_items(&items[item], slice, gone));
            }
            start = end;
        }
    }

    fn settle_patterns(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        out: &mut [Item],
        resources: &mut Dict,
        (invoked, kept_patterns): (&Invoked, &mut CosSet<Name>),
        (dropped_pattern_paints, dropped_from_forms): (&[(Name, Bounds)], CosSet<Name>),
        (ctm, regions): (Matrix, &[Bounds]),
    ) -> Result<(bool, CosSet<Name>)> {
        if let Invoked::Names(names) = invoked {
            for (category, name) in names.iter() {
                if *category == b"Pattern" {
                    kept_patterns.insert(name.clone());
                }
            }
        }
        let mut changed = false;
        let mut pruned_patterns = CosSet::new();
        if regions.is_empty()
            || (dropped_pattern_paints.is_empty() && dropped_from_forms.is_empty())
        {
            return Ok((false, pruned_patterns));
        }
        let mut dropped_names: CosSet<Name> = dropped_from_forms;
        for (name, _) in dropped_pattern_paints {
            dropped_names.insert(name.clone());
        }
        let any_inherited = matches!(invoked, Invoked::Any);
        for name in dropped_names.into_sorted_vec() {
            if !any_inherited && !kept_patterns.contains(&name) {
                if neutralize_pattern_ops(out, &name) {
                    changed = true;
                }
                if remove_pattern_resource(overlay, resources, &name)? {
                    changed = true;
                }
                pruned_patterns.insert(name);
            } else {
                let paints: Vec<Bounds> = dropped_pattern_paints
                    .iter()
                    .filter(|(n, _)| n == &name)
                    .map(|(_, bounds)| *bounds)
                    .collect();
                if !paints.is_empty()
                    && self.redact_kept_pattern(overlay, resources, &name, &paints, ctm, regions)?
                {
                    changed = true;
                }
            }
        }
        Ok((changed, pruned_patterns))
    }

    /// Removes the metadata of the inline images. Returns the images that
    /// hold a match, and `true` when an image changed.
    fn inline_images(
        &mut self,
        items: &mut [Item],
        doc: &CosDoc<'_>,
    ) -> Result<(Vec<usize>, bool)> {
        let mut held = Vec::new();
        let mut is_stripped = false;
        if self.patterns.is_empty() && !self.strips_images {
            return Ok((held, is_stripped));
        }
        let images = items.iter_mut().enumerate().filter_map(|(index, item)| {
            let Item::Image { dict, data } = item else {
                return None;
            };
            Some((index, dict, data))
        });
        for (index, dict, data) in images {
            let Some((mut decoded, codec)) = inline_image(dict, data, doc)? else {
                if self.holds_pattern(data) {
                    held.push(index);
                } else {
                    self.stats.unchecked += 1;
                }
                continue;
            };
            let format = image::format(&codec);
            let mut is_read = true;
            if let Some(format) = format.filter(|_| self.strips_images) {
                let clean = format.without(&decoded, true, &|_| false);
                is_read = clean.is_some();
                if let Some(clean) = clean.filter(|clean| *clean != decoded) {
                    for key in [&b"F"[..], b"DP", b"L"] {
                        dict.remove(key);
                    }
                    // The samples can hold `EI`, which ends the data of the image.
                    let filter = ("ASCIIHexDecode".into(), None);
                    *dict = image::with_codec(dict, &[&[filter], &codec[..]].concat());
                    let mut string = Vec::new();
                    let samples = Object::String(PdfString::hex(clean.as_slice()));
                    write_object(&samples, &mut string);
                    // The data has the `>` of a hexadecimal string and not the `<`.
                    *data = string.split_off(1);
                    decoded = clean;
                    is_stripped = true;
                }
            }
            if image::holds(&decoded, format, &|data| self.holds_pattern(data)) {
                held.push(index);
            } else if !is_read {
                self.stats.unchecked += 1;
            }
        }
        Ok((held, is_stripped))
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
        let stream_order: Vec<usize> = (0..glyphs.len()).collect();
        let glyph_texts: Vec<&str> = glyphs.iter().map(|glyph| glyph.text.as_str()).collect();
        for range in pattern::find(self.patterns, &glyph_texts) {
            removed[range].fill(true);
        }
        let stream_skip = line_end_hyphens(glyphs, &stream_order);
        if stream_skip.iter().any(|&skip| skip) {
            for range in pattern::find_skipping(self.patterns, &glyph_texts, &stream_skip) {
                removed[range].fill(true);
            }
        }
        let order = reading_order(glyphs);
        let texts: Vec<&str> = order.iter().map(|&at| glyphs[at].text.as_str()).collect();
        for range in pattern::find(self.patterns, &texts) {
            for &at in &order[range] {
                removed[at] = true;
            }
        }
        let read_skip = line_end_hyphens(glyphs, &order);
        if read_skip.iter().any(|&skip| skip) {
            for range in pattern::find_skipping(self.patterns, &texts, &read_skip) {
                for &at in &order[range] {
                    removed[at] = true;
                }
            }
        }
        removed
    }

    fn marked_content(
        &mut self,
        overlay: &Overlay<'_, '_>,
        item: &Item,
        lost: bool,
        resources: &Dict,
    ) -> Result<Option<Stripped>> {
        let Item::Op { operands, operator } = item else {
            return Ok(None);
        };
        let properties = match operands.get(1) {
            Some(Object::Dict(properties)) => properties.clone(),
            Some(Object::Name(name)) => {
                let named = overlay
                    .dict(resources.get(b"Properties"))?
                    .unwrap_or_default();
                match overlay.dict(named.get(name.as_bytes()))? {
                    Some(properties) => properties,
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        if lost
            && let Some(mcid) = properties.get_int(b"MCID")
            && let Some(owner) = self.stack.last().copied().or(self.page)
        {
            self.lost.insert(Span { owner, mcid });
        }
        let mut kept = properties.clone();
        for key in TEXT_KEYS.split(' ') {
            let Some(Object::String(value)) = overlay.object(properties.get(key.as_bytes()))?
            else {
                continue;
            };
            if lost || pattern::scrub(self.patterns, &text::decode(&value.bytes)).is_some() {
                kept.remove(key.as_bytes());
                self.stats.strings += 1;
            }
        }
        if kept == properties {
            return Ok(None);
        }
        Ok(Some(match &operands[1] {
            Object::Name(name) => Stripped::Named(name.clone(), kept),
            _ => Stripped::Inline(Item::op(
                operator,
                vec![operands[0].clone(), Object::Dict(kept)],
            )),
        }))
    }

    fn redacted_form(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        r: ObjRef,
        ctm: Matrix,
        parent_resources: &Dict,
        regions: &[Bounds],
    ) -> Result<FormResult> {
        if self.stack.contains(&r) {
            return Ok(FormResult::Cycle);
        }
        if self.stack.len() >= overlay.limits().max_depth {
            return Err(CosError::Limit(Limit::Depth));
        }
        let Some(source) = self.source(overlay, r)? else {
            return Ok(FormResult::Same {
                inherits: Invoked::none(),
            });
        };
        let inherited = source.own.is_none().then(|| {
            let mut bytes = Vec::new();
            write_dict(parent_resources, &mut bytes);
            bytes
        });
        let key = (
            r,
            ctm.0.map(|value| (value * 1000.0).round() as i64),
            inherited,
        );
        if let Some((found, work)) = self.forms.get(&key) {
            overlay
                .limits()
                .run_forms(&mut self.work, work.ops, work.glyphs)?;
            return Ok(found.clone());
        }
        self.walked.insert(r);
        let own = source.own.clone();
        let Some(data) = &source.data else {
            let inherits = match own {
                Some(_) => Invoked::none(),
                None => Invoked::Any,
            };
            return Ok(FormResult::Same { inherits });
        };
        let (items, unused) = content::parse_all(data, overlay.limits())?;
        let is_stale = self.is_stale(data, &unused)?;
        let resources = own.clone().unwrap_or_else(|| parent_resources.clone());
        let before = self.work;
        self.stack.push(r);
        let outcome = self.redact(overlay, items, resources, ctm, regions);
        self.stack.pop();
        let mut outcome = outcome?;
        let work = FormWork {
            ops: self.work.ops - before.ops,
            glyphs: self.work.glyphs - before.glyphs,
        };
        let renamed = self.names.clean_items(&mut outcome.items)?;
        let result = if outcome.changed || renamed || is_stale {
            let mut dict = source.dict.clone();
            let inherits = if own.is_some() || outcome.resources != *parent_resources {
                dict.insert("Resources", Object::Dict(outcome.resources));
                Invoked::none()
            } else {
                outcome.invoked
            };
            let copy = overlay.add(Node::Stream(encoded(dict, &outcome.items)?))?;
            self.redacted.insert(copy);
            self.copies.insert(r, copy);
            FormResult::Changed {
                copy,
                boxes: outcome.boxes,
                inherits,
                pruned_patterns: if own.is_some() {
                    CosSet::new()
                } else {
                    outcome.pruned_patterns
                },
            }
        } else {
            let inherits = match own {
                Some(_) => Invoked::none(),
                None => outcome.invoked,
            };
            FormResult::Same { inherits }
        };
        self.forms.insert(key, (result.clone(), work));
        Ok(result)
    }

    /// The dictionary, the own resources and the content of the form `r`,
    /// read one time for each page.
    fn source(&mut self, overlay: &Overlay<'_, '_>, r: ObjRef) -> Result<Option<Rc<FormSource>>> {
        if let Some(found) = self.sources.get(&r) {
            return Ok(found.clone());
        }
        let mut source = None;
        if let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))? {
            let data = skip_damage(overlay.decode(&stream))?;
            source = Some(Rc::new(FormSource {
                own: overlay.dict(stream.dict.get(b"Resources"))?,
                data,
                dict: stream.dict,
            }));
        }
        self.sources.insert(r, source.clone());
        Ok(source)
    }

    fn redact_kept_pattern(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        resources: &mut Dict,
        name: &Name,
        paints: &[Bounds],
        base_ctm: Matrix,
        regions: &[Bounds],
    ) -> Result<bool> {
        let Some(mut patterns) = overlay.dict(resources.get(b"Pattern"))? else {
            return Ok(false);
        };
        let Some((r, stream)) = overlay.stream(patterns.get(name.as_bytes()))? else {
            return Ok(false);
        };
        let Some(tiling) = TilingPattern::from_dict(overlay, &stream.dict)? else {
            return Ok(false);
        };
        let mut pattern_regions = Vec::new();
        'outer: for &paint_bounds in paints {
            for &region in regions {
                let Some(hit) = paint_bounds.intersection(region) else {
                    continue;
                };
                match tiling.tile_matrices(hit, base_ctm) {
                    TileSpan::Tiles(matrices) => {
                        for tile_ctm in matrices {
                            if let Some(inv) = tile_ctm.invert() {
                                let local = inv.bounds(hit);
                                if let Some(clipped) = local.intersection(tiling.bbox) {
                                    pattern_regions.push(clipped);
                                }
                            } else {
                                pattern_regions.clear();
                                pattern_regions.push(tiling.bbox);
                                break 'outer;
                            }
                        }
                    }
                    TileSpan::TooMany => {
                        pattern_regions.clear();
                        pattern_regions.push(tiling.bbox);
                        break 'outer;
                    }
                }
            }
        }
        if pattern_regions.is_empty() {
            return Ok(false);
        }
        let Some(copy) = self.redacted_pattern(overlay, r, &pattern_regions)? else {
            return Ok(false);
        };
        patterns.insert(name.clone(), Object::Ref(copy));
        resources.insert("Pattern", Object::Dict(patterns));
        Ok(true)
    }

    fn redacted_pattern(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        r: ObjRef,
        pattern_regions: &[Bounds],
    ) -> Result<Option<ObjRef>> {
        if self.stack.contains(&r) {
            return Ok(None);
        }
        if self.stack.len() >= overlay.limits().max_depth {
            return Err(CosError::Limit(Limit::Depth));
        }
        let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))? else {
            return Ok(None);
        };
        let Some(data) = skip_damage(overlay.decode(&stream))? else {
            self.stats.unchecked += 1;
            return Ok(None);
        };
        self.walked.insert(r);
        let (items, unused) = content::parse_all(&data, overlay.limits())?;
        let is_stale = self.is_stale(&data, &unused)?;
        let pat_resources = overlay
            .dict(stream.dict.get(b"Resources"))?
            .unwrap_or_default();
        self.stack.push(r);
        let outcome = self.redact(
            overlay,
            items,
            pat_resources,
            Matrix::IDENTITY,
            pattern_regions,
        );
        self.stack.pop();
        let mut outcome = outcome?;
        let renamed = self.names.clean_items(&mut outcome.items)?;
        if !(outcome.changed || renamed || is_stale) {
            return Ok(None);
        }
        let mut dict = stream.dict.clone();
        dict.insert("Resources", Object::Dict(outcome.resources));
        let copy = overlay.add(Node::Stream(encoded(dict, &outcome.items)?))?;
        self.redacted.insert(copy);
        self.copies.insert(r, copy);
        Ok(Some(copy))
    }

    pub(crate) fn appearance(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        r: ObjRef,
        resources: &Dict,
    ) -> Result<()> {
        self.work = FormWork::default();
        self.sources.clear();
        if let FormResult::Changed { copy, .. } =
            self.redacted_form(overlay, r, Matrix::IDENTITY, resources, &[])?
        {
            let node = overlay.get(copy)?;
            overlay.set(r, node);
            self.copies.remove(&r);
        }
        Ok(())
    }
}

fn neutralize_pattern_ops(items: &mut [Item], name: &Name) -> bool {
    let mut changed = false;
    for item in items {
        if let Item::Op { operator, operands } = item
            && matches!(operator.as_slice(), b"scn" | b"SCN")
            && matches!(operands.last(), Some(Object::Name(n)) if n == name)
        {
            *operator = if operator == b"SCN" {
                b"G".to_vec()
            } else {
                b"g".to_vec()
            };
            *operands = vec![Object::Int(0)];
            changed = true;
        }
    }
    changed
}

fn remove_pattern_resource(
    overlay: &Overlay<'_, '_>,
    resources: &mut Dict,
    name: &Name,
) -> Result<bool> {
    let Some(mut patterns) = overlay.dict(resources.get(b"Pattern"))? else {
        return Ok(false);
    };
    if patterns.remove(name.as_bytes()).is_none() {
        return Ok(false);
    }
    if patterns.is_empty() {
        resources.remove(b"Pattern");
    } else {
        resources.insert("Pattern", Object::Dict(patterns));
    }
    Ok(true)
}

fn prune(overlay: &Overlay<'_, '_>, resources: &mut Dict, invoked: &Invoked) -> Result<()> {
    let Invoked::Names(names) = invoked else {
        return Ok(());
    };
    for category in [&b"XObject"[..], b"Shading"] {
        let Some(named) = overlay.dict(resources.get(category))? else {
            continue;
        };
        let mut kept = Dict::new();
        for (name, value) in named.iter() {
            if names.contains(&(category, name.clone())) {
                kept.insert(name.clone(), value.clone());
            }
        }
        if kept.len() == named.len() {
            continue;
        }
        if kept.is_empty() {
            resources.remove(category);
        } else {
            resources.insert(Name::new(category), Object::Dict(kept));
        }
    }
    Ok(())
}

pub(crate) fn encoded(mut dict: Dict, items: &[Item]) -> Result<Stream> {
    let mut data = Vec::new();
    content::write(items, &mut data);
    for key in [&b"Filter"[..], b"DecodeParms", b"Length", b"DL"] {
        dict.remove(key);
    }
    dict.insert_name("Filter", "FlateDecode");
    Ok(Stream::owned(dict, flate_encode(&data)?))
}

fn is_path_op(item: &Item) -> bool {
    matches!(item, Item::Op { operator, .. } if is_one_of(operator, PATH_OPERATORS))
}

fn fresh_name(overlay: &Overlay<'_, '_>, resources: &Dict, name: &Name) -> Result<Name> {
    let xobjects = overlay.dict(resources.get(b"XObject"))?.unwrap_or_default();
    let base = String::from_utf8_lossy(name.as_bytes()).into_owned();
    Ok((0usize..)
        .map(|index| Name::from(format!("{base}R{index}").as_str()))
        .find(|candidate| xobjects.get(candidate.as_bytes()).is_none())
        .unwrap_or_else(|| name.clone()))
}

/// Adds an advance to a `TJ` array and joins it with an advance just
/// before it, so the array never shows the width of each removed glyph.
fn push_advance(parts: &mut Vec<Object>, advance: f64) {
    if let Some(last) = parts.last_mut()
        && let Some(before) = last.as_number()
    {
        *last = number(before + advance);
    } else {
        parts.push(number(advance));
    }
}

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
                push_advance(out, glyph.tj_advance);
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
                    other => match other.as_number() {
                        Some(advance) => push_advance(&mut parts, advance),
                        None => parts.push(other.clone()),
                    },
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
