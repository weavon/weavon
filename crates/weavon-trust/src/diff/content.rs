use weavon_core::SortCold as _;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    Dict, IncrementalWriter, LeakPlace, ObjRef, Object, Page, Rect, RedactTarget, verify_redaction,
};

use super::Diff;
use super::geometry::{inner, overlap};
use super::overlay::{Overlay, is_hidden};
use super::paint::{LOOKS, appearances, has_drawings, paint};
use crate::error::{Result, TrustError};
use crate::report::FindingKind;

impl Diff<'_> {
    pub(super) fn covered_content(&mut self, pages: &[Page]) -> Result<()> {
        let mut overlays = self.opaque_overlays()?;
        if overlays.is_empty() {
            return Ok(());
        }
        overlays.sort_cold_by_key(|overlay| overlay.page);
        let by_page = || overlays.chunk_by(|a, b| a.page == b.page);
        let touched = by_page().map(|overlays| overlays[0].page);
        let covers_text = self.text_below(&overlays, pages, touched)?;
        for (overlay, covers_text) in overlays.iter().zip(covers_text) {
            if covers_text {
                self.finding(FindingKind::Overlay, overlay.object, Some(overlay.page));
            }
        }
        for overlays in by_page() {
            let index = overlays[0].page;
            let Some(page) = pages.get(index) else {
                continue;
            };
            let annotations = self.visible_annotations(page)?;
            let areas: Vec<Rect> = overlays.iter().map(|overlay| inner(overlay.rect)).collect();
            let has_drawings = has_drawings(self.signed(), page, &areas, &mut self.budget)?;
            for ((overlay, area), has_drawing) in overlays.iter().zip(areas).zip(has_drawings) {
                self.budget.take(annotations.len())?;
                let is_own = |object: Option<ObjRef>| object.is_some() && object == overlay.object;
                let is_below = |&(object, rect): &(_, Rect)| !is_own(object) && overlap(area, rect);
                if has_drawing || annotations.iter().any(is_below) {
                    self.finding(FindingKind::Overlay, overlay.object, Some(index));
                }
            }
        }
        Ok(())
    }

    fn visible_annotations(&mut self, page: &Page) -> Result<Vec<(Option<ObjRef>, Rect)>> {
        let mut annotations = Vec::new();
        for annotation in self.budget.array(self.before, page.get(b"Annots"))? {
            let dict = self.budget.dict(self.before, Some(&annotation))?;
            let dict = dict.unwrap_or_default();
            if let Some(rect) = self.rect(self.before, &dict)?
                && self.is_visible(&dict, rect)?
            {
                annotations.push((annotation.as_reference(), rect));
            }
        }
        Ok(annotations)
    }

    fn is_visible(&mut self, annotation: &Dict, rect: Rect) -> Result<bool> {
        let has_type = |name: &[u8]| annotation.has_name(b"Subtype", name);
        if is_hidden(annotation) || has_type(b"Popup") || has_type(b"Link") {
            return Ok(false);
        }
        let signed = self.signed();
        if !appearances(signed, annotation, LOOKS[0], &mut self.budget)?.is_empty() {
            let paint = paint(signed, annotation, LOOKS[0], rect, &mut self.budget)?;
            return Ok(!paint.is_empty());
        }
        Ok(!has_type(b"Widget") || annotation.get(b"V").is_some())
    }

    fn text_below(
        &mut self,
        overlays: &[Overlay],
        pages: &[Page],
        touched: impl Iterator<Item = usize>,
    ) -> Result<Vec<bool>> {
        let mut writer = IncrementalWriter::new(self.before)?;
        for page in touched.filter_map(|index| pages.get(index)) {
            let mut dict = page.dict.clone();
            dict.insert("Annots", Object::Array(Vec::new()));
            writer.set_object(page.r, Object::Dict(dict));
        }
        let mut copy = Vec::new();
        writer.write_to(&mut copy)?;
        let targets: Vec<RedactTarget> = overlays
            .iter()
            .map(|overlay| RedactTarget::Region {
                page: overlay.page + 1,
                rect: inner(overlay.rect),
            })
            .collect();
        let report = verify_redaction(&SliceSource(copy), &targets, self.limits.cos.clone());
        match report.map_err(TrustError::from) {
            Ok(report) => {
                let mut covered = vec![!report.unchecked.is_empty(); overlays.len()];
                for leak in report.leaks {
                    covered[leak.target] |= matches!(leak.place, LeakPlace::Area { .. });
                }
                Ok(covered)
            }
            Err(error) if error.is_damage() => Ok(vec![true; overlays.len()]),
            Err(error) => Err(error),
        }
    }
}
