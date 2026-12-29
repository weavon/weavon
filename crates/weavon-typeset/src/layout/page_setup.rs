use super::*;

/// Resolved dimensions and insets of one page. `top`, `right`, `bottom` and
/// `left` are the content insets: the page margin plus the page border and
/// padding. `margin_*` are the page margins alone, where margin boxes sit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PageGeom {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) top: f64,
    pub(crate) right: f64,
    pub(crate) bottom: f64,
    pub(crate) left: f64,
    pub(crate) margin_top: f64,
    pub(crate) margin_right: f64,
    pub(crate) margin_bottom: f64,
    pub(crate) margin_left: f64,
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

    pub(super) fn group_with_blank(&self, page_index: usize, blank: bool) -> PageGroup<'_> {
        PageGroup {
            name: self.name(page_index),
            position: self.group_position(page_index),
            blank,
        }
    }
}

/// The printed number of each page, from the `counter-reset: page` rules,
/// and the named page counters of each page from `counter-reset` and
/// `counter-increment` declarations on `@page` rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PageCounter {
    pub(super) pages: Vec<u64>,
    pub(super) named: Vec<Vec<(String, i64)>>,
}

/// The most named page counters that one page keeps.
const MAX_PAGE_COUNTERS: usize = 64;

impl PageCounter {
    pub(super) fn compute(
        rules: &PageRules,
        names: &PageNames,
        count: usize,
        blank: &[bool],
    ) -> Self {
        let mut values = Vec::with_capacity(count);
        let mut named_pages = Vec::with_capacity(count);
        let mut current: Vec<(String, i64)> = Vec::new();
        let mut resets = Vec::new();
        let mut increments = Vec::new();
        for page_index in 0..count {
            let is_blank = blank.get(page_index).copied().unwrap_or(false);
            let group = names.group_with_blank(page_index, is_blank);
            let start = rules.page_counters(page_index, group, &mut resets, &mut increments);
            for (name, value) in &resets {
                set_counter(&mut current, name, *value);
            }
            for (name, value) in &increments {
                add_counter(&mut current, name, *value);
            }
            let value = match start {
                Some(start) => start,
                None => values
                    .last()
                    .map_or(1, |previous: &u64| previous.saturating_add(1)),
            };
            values.push(value);
            let mut snapshot = current.clone();
            snapshot.sort_by(|a, b| a.0.cmp(&b.0));
            named_pages.push(snapshot);
        }
        PageCounter {
            pages: values,
            named: named_pages,
        }
    }

    pub(super) fn get(&self, page_index: usize) -> u64 {
        self.pages.get(page_index).copied().unwrap_or(1)
    }

    /// The value of the named page counter `name` on `page_index`.
    pub(super) fn named_value(&self, page_index: usize, name: &str) -> Option<i64> {
        self.named
            .get(page_index)?
            .binary_search_by(|(key, _)| key.as_str().cmp(name))
            .ok()
            .map(|i| self.named[page_index][i].1)
    }
}

fn set_counter(counters: &mut Vec<(String, i64)>, name: &str, value: i64) {
    match counters.binary_search_by(|(key, _)| key.as_str().cmp(name)) {
        Ok(i) => counters[i].1 = value,
        Err(i) if counters.len() < MAX_PAGE_COUNTERS => {
            counters.insert(i, (name.to_owned(), value))
        }
        Err(_) => {}
    }
}

fn add_counter(counters: &mut Vec<(String, i64)>, name: &str, delta: i64) {
    match counters.binary_search_by(|(key, _)| key.as_str().cmp(name)) {
        Ok(i) => counters[i].1 = counters[i].1.saturating_add(delta),
        Err(i) if counters.len() < MAX_PAGE_COUNTERS => {
            counters.insert(i, (name.to_owned(), delta))
        }
        Err(_) => {}
    }
}

impl Settings {
    /// Resolves the geometry for 0-based `page_index`, applying `@page`,
    /// `@page :left` / `@page :right`, `@page :first`, `@page :blank` and
    /// named page rules while preserving at least a 72 pt content box.
    pub(crate) fn page_geom(&self, page_index: usize, names: &PageNames) -> PageGeom {
        self.page_geom_with_blank(page_index, names, false)
    }

    pub(crate) fn page_geom_with_blank(
        &self,
        page_index: usize,
        names: &PageNames,
        blank: bool,
    ) -> PageGeom {
        let mut width = self.width;
        let mut height = self.height;
        let dims = self
            .sheet
            .page
            .page_dims(page_index, names.group_with_blank(page_index, blank));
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
        let mut margin_top = dims.margin_top.unwrap_or(self.margin);
        let mut margin_right = dims.margin_right.unwrap_or(self.margin);
        let mut margin_bottom = dims.margin_bottom.unwrap_or(self.margin);
        let mut margin_left = dims.margin_left.unwrap_or(self.margin);
        let mut top = margin_top + dims.border[0] + dims.pad[0];
        let mut right = margin_right + dims.border[1] + dims.pad[1];
        let mut bottom = margin_bottom + dims.border[2] + dims.pad[2];
        let mut left = margin_left + dims.border[3] + dims.pad[3];
        if !left.is_finite()
            || !right.is_finite()
            || left < 0.0
            || right < 0.0
            || width - left - right < 72.0
        {
            let fallback = self.margin.min(((width - 72.0) * 0.5).max(0.0));
            left = fallback;
            right = fallback;
            margin_left = fallback;
            margin_right = fallback;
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
            margin_top = fallback;
            margin_bottom = fallback;
        }
        let page = PageGeom {
            width,
            height,
            top,
            right,
            bottom,
            left,
            margin_top,
            margin_right,
            margin_bottom,
            margin_left,
        };
        if self.vertical { page.turned() } else { page }
    }
}
