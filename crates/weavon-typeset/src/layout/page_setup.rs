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
    pages: Vec<u64>,
    named: Vec<NamedCounter>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct NamedCounter {
    name: String,
    changes: Vec<(usize, i64)>,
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
        if !rules.has_counters() {
            return Self::default();
        }
        let mut counters = Self {
            pages: Vec::with_capacity(count),
            named: Vec::new(),
        };
        for page_index in 0..count {
            let is_blank = blank.get(page_index).copied().unwrap_or(false);
            let group = names.group_with_blank(page_index, is_blank);
            let declarations = rules.page_counters(page_index, group);
            for (name, value) in declarations.resets {
                counters.record(page_index, name, *value, true);
            }
            let mut step = None;
            for (name, value) in declarations.increments {
                if name.eq_ignore_ascii_case("page") {
                    step = Some(step.unwrap_or(0i64).saturating_add(*value));
                } else {
                    counters.record(page_index, name, *value, false);
                }
            }
            let previous = counters.pages.last().copied().unwrap_or(0);
            counters.pages.push(
                declarations
                    .start
                    .unwrap_or_else(|| previous.saturating_add_signed(step.unwrap_or(1))),
            );
        }
        counters
    }

    pub(super) fn get(&self, page_index: usize) -> u64 {
        self.pages
            .get(page_index)
            .copied()
            .unwrap_or_else(|| (page_index as u64).saturating_add(1))
    }

    pub(super) fn named_value(&self, page_index: usize, name: &str) -> Option<i64> {
        let i = self
            .named
            .binary_search_by(|c| c.name.as_str().cmp(name))
            .ok()?;
        let changes = &self.named[i].changes;
        let end = changes.partition_point(|(page, _)| *page <= page_index);
        changes.get(..end)?.last().map(|(_, value)| *value)
    }

    fn record(&mut self, page: usize, name: &str, value: i64, reset: bool) {
        let i = match self.named.binary_search_by(|c| c.name.as_str().cmp(name)) {
            Ok(i) => i,
            Err(i) if self.named.len() < MAX_PAGE_COUNTERS => {
                self.named.insert(
                    i,
                    NamedCounter {
                        name: name.to_owned(),
                        changes: Vec::new(),
                    },
                );
                i
            }
            Err(_) => return,
        };
        let changes = &mut self.named[i].changes;
        if let Some((last, previous)) = changes.last_mut() {
            let next = if reset {
                value
            } else {
                previous.saturating_add(value)
            };
            if *last == page {
                *previous = next;
            } else if *previous != next {
                changes.push((page, next));
            }
        } else {
            changes.push((page, value));
        }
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
