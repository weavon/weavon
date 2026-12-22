use super::*;

/// Resolved dimensions and four-sided margins of one page.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PageGeom {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) top: f64,
    pub(crate) right: f64,
    pub(crate) bottom: f64,
    pub(crate) left: f64,
}

/// The page names of each page of a document, sorted by page index.
///
/// A page takes the name of the first box on it. `None` is the page without
/// a name that follows a named box. A page without an entry keeps the name
/// of the page before it, so the name carries on until another box sets a
/// new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PageNames(pub(super) Vec<(usize, Option<String>)>);

impl PageNames {
    /// The page name of 0-based `page_index`.
    pub(crate) fn name(&self, page_index: usize) -> Option<&str> {
        let at = self.0.partition_point(|(p, _)| *p <= page_index);
        self.0.get(at.checked_sub(1)?)?.1.as_deref()
    }

    /// Names the page `page_index` and the pages after it. The layout starts
    /// a name only at the top of a page, so the name replaces the name of an
    /// outer box that starts on the same page.
    pub(super) fn start(&mut self, page_index: usize, name: Option<&str>) {
        let mut at = self.0.partition_point(|(p, _)| *p <= page_index);
        if let Some(last) = at.checked_sub(1)
            && self.0.get(last).is_some_and(|(p, _)| *p == page_index)
        {
            self.0.remove(last);
            at = last;
        }
        if self.name(page_index) != name {
            self.0.insert(at, (page_index, name.map(str::to_owned)));
        }
    }

    /// The page of the earliest entry in the run of entries that share the
    /// name of `page_index`.
    pub(super) fn group_start(&self, page_index: usize) -> usize {
        let mut at = self.0.partition_point(|(p, _)| *p <= page_index);
        let Some(last) = at.checked_sub(1) else {
            return page_index;
        };
        at = last;
        while let Some(previous) = at.checked_sub(1) {
            if self.0.get(previous).map(|(_, n)| n) != self.0.get(at).map(|(_, n)| n) {
                break;
            }
            at = previous;
        }
        self.0.get(at).map_or(page_index, |(p, _)| *p)
    }

    /// The 1-based position of `page_index` inside its named group.
    ///
    /// A page without a name is its own group, so every unnamed page counts
    /// from one.
    pub(crate) fn group_position(&self, page_index: usize) -> usize {
        match self.name(page_index) {
            Some(_) => page_index - self.group_start(page_index) + 1,
            None => 1,
        }
    }

    /// The pages of the named group of `page_index`, up to the next name or
    /// the last page.
    pub(crate) fn group_len(&self, page_index: usize, count: usize) -> Option<usize> {
        let name = self.name(page_index)?;
        let after = self.0.partition_point(|(p, _)| *p <= page_index);
        let end = self
            .0
            .get(after..)
            .and_then(|rest| rest.iter().find(|(_, n)| n.as_deref() != Some(name)))
            .map_or(count, |(p, _)| (*p).min(count));
        Some(end.saturating_sub(self.group_start(page_index)))
    }

    pub(super) fn group(&self, page_index: usize) -> PageGroup<'_> {
        PageGroup {
            name: self.name(page_index),
            position: self.group_position(page_index),
        }
    }
}

/// The printed number of each page, from `counter-reset: page` rules.
///
/// The page counter counts up from 1. The first page of a named group takes
/// the `counter-reset: page N` value of its `@page` rules, and the pages
/// after it count on from there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PageCounter(pub(super) Vec<u64>);

impl PageCounter {
    pub(super) fn compute(rules: &PageRules, names: &PageNames, count: usize) -> Self {
        let mut values = Vec::with_capacity(count);
        for page_index in 0..count {
            let group = names.group(page_index);
            // The reset of a named group applies to its first page only.
            let named_start = group.name.filter(|_| group.position == 1).and_then(|name| {
                rules
                    .named_rule(name)
                    .and_then(|rule| rule.first.page_counter_start)
                    .map(|start| (Some(name), start))
            });
            let first_page_start = (page_index == 0)
                .then_some(rules.first.page_counter_start)
                .flatten()
                .map(|start| (None, start));
            let value = match named_start.or(first_page_start) {
                Some((_, start)) => start,
                None => values
                    .last()
                    .map_or(1, |previous: &u64| previous.saturating_add(1)),
            };
            values.push(value);
        }
        PageCounter(values)
    }

    pub(super) fn get(&self, page_index: usize) -> u64 {
        self.0.get(page_index).copied().unwrap_or(1)
    }
}

impl Settings {
    /// Resolves the geometry for 0-based `page_index`, applying `@page`,
    /// `@page :left` / `@page :right`, `@page :first`, and named page rules
    /// while preserving at least a 72 pt content box.
    pub(crate) fn page_geom(&self, page_index: usize, names: &PageNames) -> PageGeom {
        let mut width = self.width;
        let mut height = self.height;
        let dims = self
            .sheet
            .page
            .page_dims(page_index, names.group(page_index));
        // The lines of a vertical document have one length on all pages.
        if let Some(size) = dims.size.filter(|_| !self.vertical) {
            let (rw, rh) = size.dimensions();
            if rw.is_finite()
                && (72.0..=14_400.0).contains(&rw)
                && rh.is_finite()
                && (72.0..=14_400.0).contains(&rh)
            {
                width = rw;
                height = rh;
            }
        }
        let mut top = dims.margin_top.unwrap_or(self.margin);
        let mut right = dims.margin_right.unwrap_or(self.margin);
        let mut bottom = dims.margin_bottom.unwrap_or(self.margin);
        let mut left = dims.margin_left.unwrap_or(self.margin);
        if !left.is_finite()
            || !right.is_finite()
            || left < 0.0
            || right < 0.0
            || width - left - right < 72.0
        {
            let fallback = self.margin.min(((width - 72.0) * 0.5).max(0.0));
            left = fallback;
            right = fallback;
        }
        if !top.is_finite()
            || !bottom.is_finite()
            || top < 0.0
            || bottom < 0.0
            || height - top - bottom < 72.0
        {
            let fallback = self.margin.min(((height - 72.0) * 0.5).max(0.0));
            top = fallback;
            bottom = fallback;
        }
        let page = PageGeom {
            width,
            height,
            top,
            right,
            bottom,
            left,
        };
        if self.vertical { page.turned() } else { page }
    }
}
