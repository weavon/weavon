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
                        self.glyphs(overlay, &data, &[r], &pat_resources, tile_ctm, stack)?;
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
                let inner = self.glyphs(overlay, &data, &[r], &pat_resources, single_ctm, stack)?;
                stack.pop();
                if !inner.glyphs.is_empty() || !inner.painted.is_empty() {
                    painted.push(paint_bounds);
                }
            }
        }
        Ok(())
    }
}
