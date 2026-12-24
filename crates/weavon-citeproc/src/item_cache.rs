//! The evaluations of cited items that the passes of a document share.
//!
//! Disambiguation evaluates each citation several times. The evaluation of an
//! item with no locator depends only on its reference, on the disambiguation
//! data of the reference and on the state that the evaluation read. So the
//! passes keep it, and a later pass evaluates only what changed.

use std::rc::Rc;

use weavon_ast::Inline;

use crate::citeproc::{Citation, CitationItem, Engine};
use crate::disambiguate::universe;
use crate::eval::{self, EvalError};
use crate::output::{self, Output, Tag};
use crate::reference::{Date, Name, Val};
use crate::types::{Formatting, ItemType, NameOptions, Position};

/// `DisambData`: the parts of a rendered item that make it ambiguous.
/// The derived order is the order of upstream.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DisambData {
    pub item: String,
    pub names: Vec<Name>,
    pub dates: Vec<Date>,
    pub rendered: String,
}

/// What disambiguation reads from the output of an item.
pub(crate) struct Analysis {
    pub data: Rc<DisambData>,
    /// The start in `data.names` of the names of each `names` element.
    name_groups: Vec<usize>,
    /// The number of `names` elements in the part that an author-only item
    /// shows. They are the first ones.
    author_groups: usize,
    has_ibid: bool,
}

impl Analysis {
    /// `toDisambData`.
    pub(crate) fn new(item: &str, x: &Output) -> Analysis {
        let mut data = DisambData {
            item: item.to_owned(),
            names: Vec::new(),
            dates: Vec::new(),
            rendered: output::output_to_text(x),
        };
        let mut name_groups = Vec::new();
        let mut has_ibid = false;
        for y in universe(x) {
            match y {
                Output::Tagged(Tag::Names { names, .. }, _) => {
                    name_groups.push(data.names.len());
                    data.names.extend_from_slice(names);
                }
                Output::Tagged(Tag::Date(date), _) => data.dates.push((**date).clone()),
                Output::Tagged(Tag::Term(term), _) => has_ibid |= term.name == "ibid",
                _ => {}
            }
        }
        let is_names = |y: &&Output| matches!(y, Output::Tagged(Tag::Names { .. }, _));
        Analysis {
            data: Rc::new(data),
            name_groups,
            author_groups: eval::first_names(x).map_or(0, |names| {
                universe(names).into_iter().filter(is_names).count()
            }),
            has_ibid,
        }
    }

    /// The names of each `names` element that an item of `kind` shows.
    pub(crate) fn name_groups(&self, kind: ItemType) -> impl Iterator<Item = &[Name]> {
        let count = match kind {
            ItemType::AuthorOnly => self.author_groups,
            ItemType::NormalCite | ItemType::SuppressAuthor => self.name_groups.len(),
        };
        let ends = self.name_groups.iter().copied().skip(1);
        self.name_groups
            .iter()
            .zip(ends.chain([self.data.names.len()]))
            .take(count)
            .filter_map(|(&start, end)| self.data.names.get(start..end))
    }

    /// `extractTagItems`: only a normal item without the term `ibid` can be
    /// ambiguous.
    pub(crate) fn is_comparable(&self, kind: ItemType) -> bool {
        kind == ItemType::NormalCite && !self.has_ibid
    }
}

struct Entry {
    /// The cite positions, when the evaluation read them.
    positions: Option<Vec<Position>>,
    /// The note of the first cite, when the evaluation read it.
    first_note: Option<Option<Val<Vec<Inline>>>>,
    steps: usize,
    output: Output,
    analysis: Option<Rc<Analysis>>,
}

/// The evaluations of the items that have no locator, by reference.
pub(crate) struct ItemCache {
    entries: Vec<Vec<Entry>>,
    /// The number of cites that the last pass still has to evaluate.
    cites_left: Vec<usize>,
}

impl ItemCache {
    /// An empty cache for a document. The last pass evaluates `citations`.
    pub(crate) fn new(engine: &Engine, citations: &[Citation]) -> ItemCache {
        let mut cites_left = vec![0; engine.refs.len()];
        for item in citations.iter().flat_map(|citation| &citation.items) {
            if let Some(count) = engine
                .index
                .get(&item.id)
                .and_then(|&n| cites_left.get_mut(n))
            {
                *count += 1;
            }
        }
        ItemCache {
            entries: cites_left.iter().map(|_| Vec::new()).collect(),
            cites_left,
        }
    }

    /// Forgets the evaluations of a reference whose disambiguation data changed.
    pub(crate) fn forget(&mut self, reference: usize) {
        if let Some(entries) = self.entries.get_mut(reference) {
            entries.clear();
        }
    }

    fn entry(
        &mut self,
        engine: &mut Engine,
        reference: usize,
        name_options: NameOptions,
        positions: &[Position],
        item: &CitationItem,
    ) -> Result<Option<&mut Entry>, EvalError> {
        let Some(entries) = self.entries.get_mut(reference) else {
            return Ok(None);
        };
        let first_note = engine.first_note(reference);
        let known = entries.iter().position(|entry| {
            let same_positions = entry.positions.as_deref().is_none_or(|p| p == positions);
            let same_note = entry.first_note.as_ref();
            same_positions && same_note.is_none_or(|note| note.as_ref() == first_note)
        });
        if let Some(n) = known {
            let entry = entries.get_mut(n);
            if let Some(entry) = &entry {
                engine.budget.charge(entry.steps)?;
            }
            return Ok(entry);
        }
        let first_note = first_note.cloned();
        let left = engine.budget.remaining;
        let layout = &engine.style.citation;
        let (xs, used) = engine.eval_item(layout, name_options, positions, item, false)?;
        entries.push(Entry {
            positions: used.positions.get().then(|| positions.to_vec()),
            first_note: used.first_note.get().then_some(first_note),
            steps: left - engine.budget.remaining,
            output: output::formatted(Formatting::default(), xs),
            analysis: None,
        });
        Ok(entries.last_mut())
    }

    /// What disambiguation reads from an item with no locator and no affixes,
    /// or `None` when the item gives nothing. The last item of a citation
    /// takes the `suffix` of the layout.
    pub(crate) fn analyze(
        &mut self,
        engine: &mut Engine,
        name_options: NameOptions,
        positions: &[Position],
        item: &CitationItem,
        suffix: Option<&str>,
    ) -> Result<Option<Rc<Analysis>>, EvalError> {
        let reference = engine.index.get(&item.id).copied();
        if let Some(reference) = reference
            && let Some(entry) = self.entry(engine, reference, name_options, positions, item)?
        {
            if let Some(suffix) = suffix
                && item.kind != ItemType::AuthorOnly
                && let Output::Formatted(_, parts) = &entry.output
            {
                let depth = engine.max_depth.saturating_sub(1);
                eval::move_suffix_inside_display(parts, suffix, depth)?;
            }
            return Ok((!entry.output.is_null()).then(|| {
                let analysis = entry
                    .analysis
                    .get_or_insert_with(|| Rc::new(Analysis::new(&item.id, &entry.output)));
                Rc::clone(analysis)
            }));
        }
        let layout = &engine.style.citation;
        let (xs, _) = engine.eval_item(layout, name_options, positions, item, false)?;
        let x = output::formatted(Formatting::default(), xs);
        Ok(Some(Rc::new(Analysis::new(&item.id, &x))))
    }

    /// The output parts of an item in the last pass.
    pub(crate) fn take(
        &mut self,
        engine: &mut Engine,
        name_options: NameOptions,
        positions: &[Position],
        item: &CitationItem,
    ) -> Result<Vec<Output>, EvalError> {
        let reference = engine.index.get(&item.id).copied();
        if let Some(reference) = reference
            && let Some(cites_left) = self.cites_left.get_mut(reference)
        {
            *cites_left = cites_left.saturating_sub(1);
            let is_last = *cites_left == 0;
            // The prefix of a note item can change its first part.
            let has_prefix = engine.style.options.is_note_style && item.prefix.is_some();
            if item.locator.is_none()
                && item.label.is_none()
                && !has_prefix
                && let Some(entry) = self.entry(engine, reference, name_options, positions, item)?
            {
                return Ok(vec![if is_last {
                    std::mem::replace(&mut entry.output, Output::Null)
                } else if item.kind == ItemType::AuthorOnly {
                    eval::first_names(&entry.output)
                        .cloned()
                        .unwrap_or(Output::Null)
                } else {
                    entry.output.clone()
                }]);
            }
        }
        let layout = &engine.style.citation;
        let (xs, _) = engine.eval_item(layout, name_options, positions, item, false)?;
        Ok(xs)
    }
}
