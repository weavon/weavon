use super::Check;
use crate::error::Result;
use crate::geometry::{Bounds, Matrix};
use crate::object::{Dict, Name, ObjRef};
use crate::overlay::Overlay;
use crate::redact::walk::{Mark, TileSpan, TilingPattern};

impl Check<'_> {
    pub(super) fn collect_pattern_areas(
        &mut self,
        overlay: &Overlay<'_, '_>,
        resources: &Dict,
        marks: &[(usize, Mark)],
        ctm: Matrix,
        stack: &mut Vec<ObjRef>,
        painted: &mut Vec<Bounds>,
    ) -> Result<()> {
        for (_, mark) in marks {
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
                            (*bounds, ctm),
                            stack,
                            painted,
                        )?;
                    }
                }
                Mark::PatternPaint { name, bounds, .. } => {
                    self.pattern_area(overlay, resources, name, (*bounds, ctm), stack, painted)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn pattern_area(
        &mut self,
        overlay: &Overlay<'_, '_>,
        resources: &Dict,
        name: &Name,
        (paint_bounds, base_ctm): (Bounds, Matrix),
        stack: &mut Vec<ObjRef>,
        painted: &mut Vec<Bounds>,
    ) -> Result<()> {
        let hits: Vec<Bounds> = self
            .active_areas
            .iter()
            .filter_map(|&area| {
                if !paint_bounds.is_finite() {
                    Some(area)
                } else {
                    paint_bounds.intersection(area)
                }
            })
            .collect();
        if hits.is_empty() {
            return Ok(());
        }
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
            return Ok(());
        }
        let Some(data) = self.content(overlay, r, &stream)? else {
            return Ok(());
        };
        let Some(tiling) = TilingPattern::from_dict(overlay, &stream.dict)? else {
            self.unchecked.insert(r);
            return Ok(());
        };
        let pat_resources = overlay
            .dict(stream.dict.get(b"Resources"))?
            .unwrap_or_default();
        for hit in hits {
            match tiling.tile_matrices(hit, base_ctm) {
                TileSpan::Tiles(matrices) => {
                    for tile_ctm in matrices {
                        let prev_areas = std::mem::replace(&mut self.active_areas, vec![hit]);
                        stack.push(r);
                        let inner =
                            self.glyphs(overlay, &data, &[r], &pat_resources, tile_ctm, stack)?;
                        stack.pop();
                        self.active_areas = prev_areas;
                        for bounds in inner
                            .glyphs
                            .iter()
                            .map(|glyph| glyph.bounds)
                            .chain(inner.painted)
                        {
                            if !bounds.is_finite() {
                                painted.push(hit);
                            } else if let Some(clipped) = bounds.intersection(paint_bounds) {
                                painted.push(clipped);
                            }
                        }
                    }
                }
                TileSpan::TooMany => {
                    self.check_many_tiles(
                        overlay,
                        r,
                        &data,
                        &pat_resources,
                        &tiling,
                        (paint_bounds, hit, base_ctm),
                        stack,
                        painted,
                    )?;
                }
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "tiling pattern overflow check needs overlay, object ref, stream bytes, resources, tiling geometry, bounds, cycle stack, and output sink"
    )]
    fn check_many_tiles(
        &mut self,
        overlay: &Overlay<'_, '_>,
        r: ObjRef,
        data: &[u8],
        pat_resources: &Dict,
        tiling: &TilingPattern,
        (paint_bounds, hit, base_ctm): (Bounds, Bounds, Matrix),
        stack: &mut Vec<ObjRef>,
        painted: &mut Vec<Bounds>,
    ) -> Result<()> {
        let prev_areas = std::mem::take(&mut self.active_areas);
        stack.push(r);
        let inner = self.glyphs(overlay, data, &[r], pat_resources, Matrix::IDENTITY, stack)?;
        stack.pop();
        self.active_areas = prev_areas;

        let elements: Vec<Bounds> = inner
            .glyphs
            .iter()
            .map(|glyph| glyph.bounds)
            .chain(inner.painted)
            .collect();
        if elements.is_empty() {
            if pat_resources.get(b"Pattern").is_some() {
                self.unchecked.insert(r);
            }
            return Ok(());
        }
        let pattern_to_page = tiling.matrix.then(base_ctm);
        let Some(page_to_pattern) = pattern_to_page.invert() else {
            self.unchecked.insert(r);
            return Ok(());
        };
        let p_hit = page_to_pattern.bounds(hit);
        if !p_hit.is_finite() {
            self.unchecked.insert(r);
            return Ok(());
        }
        let sx = tiling.x_step.abs();
        let sy = tiling.y_step.abs();
        let mut uncertain = false;
        for elem in elements {
            if !elem.is_finite() {
                self.unchecked.insert(r);
                return Ok(());
            }
            let Some(clipped_elem) = elem.intersection(tiling.bbox) else {
                continue;
            };
            let kx_min = ((p_hit.x0 - clipped_elem.x1) / sx).ceil();
            let kx_max = ((p_hit.x1 - clipped_elem.x0) / sx).floor();
            let ky_min = ((p_hit.y0 - clipped_elem.y1) / sy).ceil();
            let ky_max = ((p_hit.y1 - clipped_elem.y0) / sy).floor();
            if !kx_min.is_finite()
                || !kx_max.is_finite()
                || !ky_min.is_finite()
                || !ky_max.is_finite()
            {
                uncertain = true;
                continue;
            }
            if kx_min > kx_max || ky_min > ky_max {
                continue;
            }
            let (kx0, kx1) = (kx_min as i64, kx_max as i64);
            let (ky0, ky1) = (ky_min as i64, ky_max as i64);
            let kxm = kx0 + (kx1 - kx0) / 2;
            let kym = ky0 + (ky1 - ky0) / 2;
            for (kx, ky) in [(kxm, kym), (kx0, ky0), (kx1, ky1)] {
                let tile_ctm =
                    Matrix::translate(kx as f64 * sx, ky as f64 * sy).then(pattern_to_page);
                let placed = tile_ctm.bounds(clipped_elem);
                if placed.overlaps(hit) {
                    painted.push(placed.intersection(paint_bounds).unwrap_or(hit));
                    return Ok(());
                }
            }
            uncertain = true;
        }
        if uncertain {
            self.unchecked.insert(r);
        }
        Ok(())
    }
}
