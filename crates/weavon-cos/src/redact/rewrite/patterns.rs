use crate::content::{self, Item};
use crate::error::{CosError, Result, skip_damage};
use crate::geometry::{Bounds, Matrix};
use crate::limits::Limit;
use crate::map::CosSet;
use crate::object::{Dict, Name, ObjRef, Object};
use crate::overlay::{Node, Overlay};
use crate::redact::walk::TilingPattern;

use super::{Invoked, Redactor, encoded};

#[derive(Default)]
pub(super) struct PatternPaints {
    pub(super) dropped: Vec<(Name, Bounds)>,
    pub(super) kept: Vec<(Name, Bounds)>,
    pub(super) dropped_from_forms: CosSet<Name>,
    pub(super) kept_names: CosSet<Name>,
    pub(super) inherited_names: CosSet<Name>,
}

impl Redactor<'_> {
    pub(super) fn settle_patterns(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        out: &mut Vec<Item>,
        resources: &mut Dict,
        invoked: &mut Invoked,
        mut paints: PatternPaints,
        (ctm, regions): (Matrix, &[Bounds]),
    ) -> Result<(bool, CosSet<Name>)> {
        if let Invoked::Names(names) = invoked {
            for (category, name) in names.iter() {
                if *category == b"Pattern" {
                    paints.kept_names.insert(name.clone());
                    paints.inherited_names.insert(name.clone());
                }
            }
            for name in paints.kept_names.iter() {
                names.insert((&b"Pattern"[..], name.clone()));
            }
        }
        let mut changed = false;
        let mut pruned_patterns = CosSet::new();
        if regions.is_empty() || (paints.dropped.is_empty() && paints.dropped_from_forms.is_empty())
        {
            return Ok((false, pruned_patterns));
        }
        let mut dropped_names: CosSet<Name> = paints.dropped_from_forms;
        for (name, _) in &paints.dropped {
            dropped_names.insert(name.clone());
        }
        let any_inherited = matches!(invoked, Invoked::Any);
        for name in dropped_names.into_sorted_vec() {
            if !any_inherited && !paints.kept_names.contains(&name) {
                if remove_pattern_ops(out, &name) {
                    changed = true;
                }
                if remove_pattern_resource(overlay, resources, &name)? {
                    changed = true;
                }
                pruned_patterns.insert(name);
            } else if !any_inherited && !paints.inherited_names.contains(&name) {
                let dropped: Vec<Bounds> = paints
                    .dropped
                    .iter()
                    .filter(|(n, _)| n == &name)
                    .map(|(_, bounds)| *bounds)
                    .collect();
                let kept: Vec<Bounds> = paints
                    .kept
                    .iter()
                    .filter(|(n, _)| n == &name)
                    .map(|(_, bounds)| *bounds)
                    .collect();
                if !dropped.is_empty()
                    && self.redact_kept_pattern(
                        overlay, resources, &name, &dropped, &kept, ctm, regions,
                    )?
                {
                    changed = true;
                }
            }
        }
        Ok((changed, pruned_patterns))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "kept tiling pattern redaction needs document overlay, resources, pattern name, dropped and kept bounds, CTM, and target regions"
    )]
    fn redact_kept_pattern(
        &mut self,
        overlay: &mut Overlay<'_, '_>,
        resources: &mut Dict,
        name: &Name,
        dropped: &[Bounds],
        kept: &[Bounds],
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
        let mut dropped_cells = Vec::new();
        for &paint_bounds in dropped {
            for &region in regions {
                let Some(hit) = paint_bounds.intersection(region) else {
                    continue;
                };
                match tiling.cell_regions(hit, base_ctm) {
                    Some(cells) => dropped_cells.extend(cells),
                    None => {
                        dropped_cells.clear();
                        dropped_cells.push(tiling.bbox);
                        break;
                    }
                }
            }
        }
        if dropped_cells.is_empty() {
            return Ok(false);
        }
        let mut kept_cells = Vec::new();
        for &paint_bounds in kept {
            let Some(cells) = tiling.cell_regions(paint_bounds, base_ctm) else {
                return Ok(false);
            };
            kept_cells.extend(cells);
        }
        if dropped_cells
            .iter()
            .all(|drop| kept_cells.iter().any(|keep| contains_bounds(*keep, *drop)))
        {
            return Ok(false);
        }
        let Some(copy) = self.redacted_pattern(overlay, r, &dropped_cells, &kept_cells)? else {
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
        preserve: &[Bounds],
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
        let outcome = self.redact_with_preserve(
            overlay,
            items,
            pat_resources,
            Matrix::IDENTITY,
            pattern_regions,
            preserve,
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
}

fn contains_bounds(outer: Bounds, inner: Bounds) -> bool {
    outer.is_finite()
        && inner.is_finite()
        && outer.x0 <= inner.x0
        && outer.y0 <= inner.y0
        && outer.x1 >= inner.x1
        && outer.y1 >= inner.y1
}

fn remove_pattern_ops(items: &mut Vec<Item>, name: &Name) -> bool {
    let before = items.len();
    items.retain(|item| {
        !matches!(
            item,
            Item::Op { operator, operands }
                if matches!(operator.as_slice(), b"scn" | b"SCN")
                    && matches!(operands.last(), Some(Object::Name(n)) if n == name)
        )
    });
    items.len() != before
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
