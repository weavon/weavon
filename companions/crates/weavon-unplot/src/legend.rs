use crate::{
    Figure, Path, Rect, RefusalReason,
    extract::{Key, scatter},
    geometry::EPS,
};
use RefusalReason::AmbiguousLegend;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct Legend {
    pub skip: BTreeSet<usize>,
    labels: BTreeMap<Key, String>,
}

impl Legend {
    pub fn name(&self, key: &Key) -> Result<Option<String>, RefusalReason> {
        if let Some(n) = self.labels.get(key) {
            return Ok(Some(n.clone()));
        }
        let mut hits = self.labels.iter().filter(|(k, _)| {
            k.color == key.color
                && k.dash == key.dash
                && (k.marker == key.marker || k.marker.is_none() || key.marker.is_none())
        });
        let name = hits.next().map(|(_, name)| name.clone());
        if hits.next().is_some() {
            return Err(AmbiguousLegend);
        }
        Ok(name)
    }
}
fn swatch(p: &Path, b: Rect) -> Option<Key> {
    if b.height() <= EPS && b.width() > 3. && p.stroke.is_some() {
        return Key::stroke(p);
    }
    if let Some((marker, _, size)) = scatter::marker(p) {
        return Key::paint(p, Some(marker), size);
    }
    if p.rectangle().is_some() {
        return Key::paint(p, None, 0.);
    }
    None
}

struct Entry {
    path: usize,
    key: Key,
    swatch: Rect,
    label: String,
    bounds: Rect,
    boxes: Vec<usize>,
}

impl Entry {
    fn aligned(&self, other: &Self) -> bool {
        let a = self.swatch;
        let b = other.swatch;
        self.key != other.key
            && self.key.marker.is_none()
            && other.key.marker.is_none()
            && (a.width() - b.width()).abs() <= EPS
            && (a.height() - b.height()).abs() <= EPS
            && ((a.left - b.left).abs() <= EPS
                && (self.bounds.left - other.bounds.left).abs() <= EPS
                || (a.bottom - b.bottom).abs() <= EPS
                    && (self.bounds.left - a.right - other.bounds.left + b.right).abs() <= EPS)
    }
}

pub(crate) fn detect(fig: &Figure, frame: Rect) -> Result<Legend, RefusalReason> {
    let mut legend = Legend::default();
    let mut entries = Vec::new();
    let mut boxes = Vec::new();
    let mut occupied = Vec::<Rect>::new();
    for (idx, p) in fig.paths.iter().enumerate() {
        let Some(r) = p.rectangle() else { continue };
        if r.width() > 22.
            && r.height() > 12.
            && p.stroke.is_some()
            && !r.same(frame)
            && (r.width() < frame.width() * 0.85 || !frame.contains(r.center()))
            && fig.text.iter().any(|t| r.contains(t.bounds.center()))
        {
            boxes.push((idx, r))
        }
    }
    if boxes.len() > 128 {
        return Err(RefusalReason::BudgetExceeded);
    }
    for (idx, p) in fig.paths.iter().enumerate() {
        let Some(b) = p.bounds() else { continue };
        if b.width() > 48.
            || b.height() > 18.
            || b.left < frame.left - EPS
            || b.bottom < frame.bottom - EPS
            || b.left > frame.right + 100.
            || b.bottom > frame.top + 60.
            || p.clip.is_some_and(|r| r.same(frame))
        {
            continue;
        }
        let Some(key) = swatch(p, b) else { continue };
        let c = b.center();
        if b.height() <= EPS
            && ((b.left - frame.left).abs() <= EPS || (b.right - frame.right).abs() <= EPS)
        {
            continue;
        }
        let mut matches = fig.text.iter().filter(|t| {
            (-1.5..=14.).contains(&(t.bounds.left - b.right))
                && (t.bounds.center().y - c.y).abs() <= (t.bounds.height() * 0.46).max(2.5)
                && crate::axes::parse_tick(&t.text).is_none()
        });
        let Some(t) = matches.next() else { continue };
        if matches.next().is_some() {
            return Err(AmbiguousLegend);
        }
        let bounds = t.bounds;
        let label = t.text.clone();
        let enclosing = boxes
            .iter()
            .filter(|(j, r)| {
                *j != idx
                    && b.corners().iter().all(|&pt| r.contains(pt))
                    && r.contains(bounds.center())
            })
            .map(|(j, _)| *j)
            .collect();
        if entries.len() >= 512 {
            return Err(RefusalReason::BudgetExceeded);
        }
        entries.push(Entry {
            path: idx,
            key,
            swatch: b,
            label,
            bounds,
            boxes: enclosing,
        });
    }
    for entry in &entries {
        if frame.contains(entry.swatch.center())
            && entry.boxes.is_empty()
            && !entries.iter().any(|other| entry.aligned(other))
        {
            continue;
        }
        if occupied
            .iter()
            .any(|b| b.intersection(entry.bounds).is_some())
            || legend.labels.values().any(|v| v == &entry.label)
            || legend
                .labels
                .insert(entry.key.clone(), entry.label.clone())
                .is_some()
        {
            return Err(AmbiguousLegend);
        }
        occupied.push(entry.bounds);
        legend.skip.insert(entry.path);
        legend.skip.extend(&entry.boxes);
    }
    Ok(legend)
}
