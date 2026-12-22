use std::collections::{BTreeMap, HashMap, HashSet};

use weavon_cos::{CosDoc, Dict, ObjRef, Object, Page};

use super::{Diff, is_window};
use crate::error::Result;
use crate::form::Field;
use crate::report::{ChangeKind, FindingKind};

/// The types of ISO 32000-2, Table 171, other than `/Widget`. A reader does
/// not list an annotation of a different type, but can show its appearance.
const TYPES: [&[u8]; 27] = [
    b"Text",
    b"Link",
    b"FreeText",
    b"Line",
    b"Square",
    b"Circle",
    b"Polygon",
    b"PolyLine",
    b"Highlight",
    b"Underline",
    b"Squiggly",
    b"StrikeOut",
    b"Caret",
    b"Stamp",
    b"Ink",
    b"Popup",
    b"FileAttachment",
    b"Sound",
    b"Movie",
    b"Screen",
    b"PrinterMark",
    b"TrapNet",
    b"Watermark",
    b"3D",
    b"Redact",
    b"Projection",
    b"RichMedia",
];

impl Diff<'_> {
    /// Each signed annotation stays as it was, in the same order, because a
    /// reader draws the last one on top. The window of a note can change,
    /// because a user can move it.
    pub(super) fn annotations(
        &mut self,
        index: usize,
        before: &Page,
        after: &Page,
        old_fields: &BTreeMap<ObjRef, &Field>,
        new_fields: &BTreeMap<ObjRef, &Field>,
    ) -> Result<()> {
        let old = self.budget.array(self.before, before.get(b"Annots"))?;
        let new = self.budget.array(self.after, after.get(b"Annots"))?;
        let places: HashMap<ObjRef, usize> = new
            .iter()
            .enumerate()
            .filter_map(|(at, annotation)| Some((annotation.as_reference()?, at)))
            .collect();
        let mut known: HashSet<ObjRef> = HashSet::new();
        let mut kept: HashSet<usize> = HashSet::new();
        let mut lowest_place = 0;
        for annotation in &old {
            let r = annotation.as_reference();
            let old_dict = self.annotation(self.before, annotation)?;
            if is_window(&old_dict) || r.is_some_and(|r| !known.insert(r)) {
                continue;
            }
            let place = match r {
                Some(r) => places.get(&r).copied().filter(|&at| at >= lowest_place),
                None => self.place_of_direct(annotation, &new, lowest_place)?,
            };
            let Some(place) = place else {
                self.finding(FindingKind::AnnotationRemoved, r, Some(index));
                continue;
            };
            lowest_place = place + 1;
            kept.insert(place);
            if r.is_none_or(|r| !old_fields.contains_key(&r)) {
                let new_dict = self.annotation(self.after, &new[place])?;
                let ignored: &[&[u8]] = &[b"M", b"P", b"Popup"];
                if !self.changed_keys(&old_dict, &new_dict, ignored)?.is_empty() {
                    self.finding(FindingKind::AnnotationChanged, r, Some(index));
                }
            }
        }
        for (at, annotation) in new.iter().enumerate() {
            let r = annotation.as_reference();
            if kept.contains(&at) || r.is_some_and(|r| known.contains(&r)) {
                continue;
            }
            let dict = self.annotation(self.after, annotation)?;
            let is_field = r.is_some_and(|r| new_fields.contains_key(&r));
            self.new_annotation(index, r, &dict, is_field)?;
        }
        Ok(())
    }

    fn annotation(&mut self, doc: &CosDoc<'_>, annotation: &Object) -> Result<Dict> {
        Ok(self.budget.dict(doc, Some(annotation))?.unwrap_or_default())
    }

    fn place_of_direct(
        &mut self,
        annotation: &Object,
        new: &[Object],
        lowest_place: usize,
    ) -> Result<Option<usize>> {
        for (at, candidate) in new.iter().enumerate().skip(lowest_place) {
            if candidate.as_reference().is_none() && self.same(Some(annotation), Some(candidate))? {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    fn new_annotation(
        &mut self,
        page: usize,
        r: Option<ObjRef>,
        dict: &Dict,
        is_field: bool,
    ) -> Result<()> {
        if dict.has_name(b"Subtype", b"Widget") {
            if !is_field {
                self.finding(FindingKind::FieldAdded, r, Some(page));
            }
        } else {
            self.change(ChangeKind::Annotation, r, Some(page));
            if !TYPES.iter().any(|name| dict.has_name(b"Subtype", name)) {
                self.finding(FindingKind::AnnotationType, r, Some(page));
            }
        }
        if self.has_action(dict)? {
            self.finding(FindingKind::Action, r, Some(page));
        }
        self.annotation_overlay(page, r, dict)
    }

    fn has_action(&mut self, annotation: &Dict) -> Result<bool> {
        if annotation.get(b"AA").is_some() {
            return Ok(true);
        }
        let Some(action) = self.budget.dict(self.after, annotation.get(b"A"))? else {
            return Ok(false);
        };
        let goes_to_a_place = action
            .get_name(b"S")
            .is_some_and(|name| matches!(name.as_bytes(), b"GoTo" | b"URI" | b"Named"));
        Ok(!goes_to_a_place || action.get(b"Next").is_some())
    }
}
