//! Disambiguation and the subsequent author substitute: a port of
//! `disambiguateCitations`, its helpers and `subsequentAuthorSubstitutes`
//! of `Citeproc.Eval` (`citeproc` 0.14.1.1).
//!
//! The searches that upstream makes over all pairs of items use maps here,
//! with the same result.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use weavon_ast::SortCold as _;

use crate::citeproc::{Citation, CitationItem, Engine};
use crate::eval::{DisambiguationData, EvalError, NameHint, initialize_name};
use crate::item_cache::{Analysis, DisambData, ItemCache};
use crate::output::{self, Output, Tag};
use crate::reference::{Name, Val};
use crate::sort::{self, SortKeyValue};
use crate::types::{
    GivenNameDisambiguationRule, ItemType, Position, SubsequentAuthorSubstituteRule,
};

/// `RenderedCitation`: the positions of the items of a citation, and what
/// disambiguation reads from each item that gives output.
struct Rendered {
    positions: Vec<Vec<Position>>,
    items: Vec<(ItemType, Rc<Analysis>)>,
}

/// Items with the same rendered text.
type Group = Vec<Rc<DisambData>>;

type States = Vec<DisambiguationData>;

/// `disambiguateCitations`: the outputs of the citations after
/// disambiguation.
pub(crate) fn disambiguate_citations(
    engine: &mut Engine,
    bib_sort_keys: &[Vec<SortKeyValue>],
    citations: &[Citation],
) -> Result<Vec<Output>, EvalError> {
    let mut ids: Vec<String> = engine.refs.iter().map(|r| r.id.clone()).collect();
    ids.sort_cold();
    let clean = |citation: &Citation| {
        let remove_affixes = |item: &CitationItem| CitationItem {
            label: None,
            locator: None,
            prefix: None,
            suffix: None,
            ..item.clone()
        };
        let items = match citation.items.as_slice() {
            [i1, i2, rest @ ..]
                if i1.kind == ItemType::AuthorOnly && i2.kind == ItemType::SuppressAuthor =>
            {
                let mut items = vec![CitationItem {
                    kind: ItemType::NormalCite,
                    ..remove_affixes(i2)
                }];
                items.extend(rest.iter().map(remove_affixes));
                items
            }
            items => items.iter().map(remove_affixes).collect(),
        };
        Citation {
            items,
            ..citation.clone()
        }
    };
    let mut all: Vec<Citation> = citations.iter().map(clean).collect();
    all.extend(ids.iter().map(|id| Citation {
        items: vec![CitationItem::new(id)],
        ..Citation::default()
    }));
    let mut cache = ItemCache::new(engine, citations);
    let mut rendered = analyze_all(engine, &mut cache, &all)?;

    let lang = engine.locale.language.clone();
    let strategy = engine.style.options.disambiguation;
    if let Some(rule) = strategy.add_given_names
        && rule != GivenNameDisambiguationRule::ByCite
    {
        let names_map = Arc::new(global_names_map(&rendered, rule, lang.as_ref()));
        for (n, (d, reference)) in engine.disamb.iter_mut().zip(&engine.refs).enumerate() {
            d.name_map = Arc::clone(&names_map);
            let has_hint = |value: &Val<_>| match value {
                Val::Names(names) => names.iter().any(|name| d.name_hint(name).is_some()),
                _ => false,
            };
            if reference.variables.values().any(has_hint) {
                cache.forget(n);
            }
        }
        rendered = analyze_all(engine, &mut cache, &all)?;
    }

    let states = engine.disamb.clone();
    let ambiguities = group_ambiguities(&rendered);
    if !ambiguities.is_empty() {
        let mut disamb = Disambiguation {
            engine,
            lang: lang.as_ref(),
            bib_sort_keys,
            citations: &all,
            rendered,
            states,
            cache: &mut cache,
        };
        disamb.analyze(ambiguities)?;
    }
    engine.clear_history();
    let layout = &engine.style.citation;
    let mut outputs = Vec::with_capacity(citations.len());
    for (group, citation) in (1..).zip(citations) {
        outputs.push(engine.eval_layout(layout, group, citation, Some(&mut cache))?);
    }
    Ok(outputs)
}

/// `renderAll`: each citation with an empty cite history at the start.
fn analyze_all(
    engine: &mut Engine,
    cache: &mut ItemCache,
    citations: &[Citation],
) -> Result<Vec<Rendered>, EvalError> {
    engine.clear_history();
    let mut out = Vec::with_capacity(citations.len());
    for (group, citation) in (1..).zip(citations) {
        let mut seen = Vec::with_capacity(citation.items.len());
        engine.walk_cites(
            group,
            citation,
            &citation.items,
            |engine, item, positions| {
                // An item reads the history before its own cite changes it.
                let analysis = analyze_item(engine, cache, citation, item, &positions, seen.len())?;
                seen.push((item.kind, positions, analysis));
                Ok(())
            },
        )?;
        let mut rendered = Rendered {
            positions: Vec::with_capacity(seen.len()),
            items: Vec::with_capacity(seen.len()),
        };
        for (kind, positions, analysis) in seen {
            rendered.positions.push(positions);
            rendered
                .items
                .extend(analysis.map(|analysis| (kind, analysis)));
        }
        out.push(rendered);
    }
    Ok(out)
}

/// The analysis of the item at `place` in a citation.
fn analyze_item(
    engine: &mut Engine,
    cache: &mut ItemCache,
    citation: &Citation,
    item: &CitationItem,
    positions: &[Position],
    place: usize,
) -> Result<Option<Rc<Analysis>>, EvalError> {
    let layout = &engine.style.citation;
    let name_options = engine.name_options(layout);
    let is_last = place + 1 == citation.items.len() && citation.suffix.is_none();
    let suffix = layout.formatting.suffix.as_deref().filter(|_| is_last);
    cache.analyze(engine, name_options, positions, item, suffix)
}

/// `universe`: the output and each part inside it, in pre-order.
pub(crate) fn universe(x: &Output) -> Vec<&Output> {
    let mut out = Vec::new();
    let mut pending = vec![x];
    while let Some(x) = pending.pop() {
        out.push(x);
        match x {
            Output::Formatted(_, parts) | Output::Linked(_, parts) => {
                pending.extend(parts.iter().rev());
            }
            Output::Tagged(_, inner) | Output::InNote(inner) => pending.push(inner),
            Output::Literal(_) | Output::Null => {}
        }
    }
    out
}

/// `groupAmbiguities`: the groups of at least two items with the same
/// rendered text, each item once.
fn group_ambiguities(rendered: &[Rendered]) -> Vec<Group> {
    let mut data: Vec<&Rc<DisambData>> = rendered
        .iter()
        .flat_map(|r| &r.items)
        .filter(|(kind, analysis)| {
            analysis.is_comparable(*kind) && !analysis.data.rendered.is_empty()
        })
        .map(|(_, analysis)| &analysis.data)
        .collect();
    data.sort_cold_by(|a, b| a.rendered.cmp(&b.rendered));
    let mut out = Vec::new();
    for run in data.chunk_by(|a, b| a.rendered == b.rendered) {
        let mut seen = HashSet::new();
        let unique: Group = run
            .iter()
            .filter(|d| seen.insert(d.item.as_str()))
            .map(|d| Rc::clone(d))
            .collect();
        if unique.len() >= 2 {
            out.push(unique);
        }
    }
    out
}

/// The names map of a global given-name rule: the hints of the names
/// whose short forms are equal.
fn global_names_map(
    rendered: &[Rendered],
    rule: GivenNameDisambiguationRule,
    lang: Option<&crate::lang::Lang>,
) -> Vec<(Name, NameHint)> {
    let primary_only = matches!(
        rule,
        GivenNameDisambiguationRule::PrimaryName
            | GivenNameDisambiguationRule::PrimaryNameWithInitials
    );
    let mut relevant: Vec<&Name> = Vec::new();
    for (kind, analysis) in rendered.iter().flat_map(|r| &r.items) {
        for names in analysis.name_groups(*kind) {
            let names = if primary_only {
                names.get(..1).unwrap_or_default()
            } else {
                names
            };
            relevant.extend(names.iter().filter(|name| name.family.is_some()));
        }
    }
    fn short(name: &Name) -> (&Option<String>, &Option<String>) {
        (&name.non_dropping_particle, &name.family)
    }
    relevant.sort_cold_by(|a, b| short(a).cmp(&short(b)).then_with(|| a.cmp(b)));
    relevant.dedup();
    let mut map: Vec<(Name, NameHint)> = Vec::new();
    for names in relevant.chunk_by(|a, b| short(a) == short(b)) {
        if names.len() <= 1 {
            continue;
        }
        // The names of a group are distinct, so another name with the same
        // initials exists when two names of the group have them.
        let initials: Vec<Option<String>> = names.iter().map(|n| initials(lang, n)).collect();
        for (name, init) in names.iter().zip(&initials) {
            let initials_match =
                init.is_some() && initials.iter().filter(|other| *other == init).count() > 1;
            let hint = match (initials_match, rule) {
                (true, GivenNameDisambiguationRule::AllNamesWithInitials)
                | (true, GivenNameDisambiguationRule::PrimaryNameWithInitials) => continue,
                (true, GivenNameDisambiguationRule::PrimaryName) => NameHint::AddGivenNameIfPrimary,
                (true, _) => NameHint::AddGivenName,
                (false, _) if primary_only => NameHint::AddInitialsIfPrimary,
                (false, _) => NameHint::AddInitials,
            };
            map.push(((*name).clone(), hint));
        }
    }
    map.sort_cold_by(|(a, _), (b, _)| a.cmp(b));
    map
}

fn initials(lang: Option<&crate::lang::Lang>, name: &Name) -> Option<String> {
    name.given
        .as_deref()
        .map(|given| initialize_name(lang, true, false, "", given))
}

/// The state of `analyzeAmbiguities`.
struct Disambiguation<'e, 'a, 'k> {
    engine: &'e mut Engine<'a>,
    lang: Option<&'k crate::lang::Lang>,
    bib_sort_keys: &'k [Vec<SortKeyValue>],
    citations: &'k [Citation],
    rendered: Vec<Rendered>,
    states: States,
    cache: &'k mut ItemCache,
}

impl Disambiguation<'_, '_, '_> {
    /// `analyzeAmbiguities`.
    fn analyze(&mut self, ambiguities: Vec<Group>) -> Result<(), EvalError> {
        let strategy = self.engine.style.options.disambiguation;
        let mut ambiguities = ambiguities;
        if !ambiguities.is_empty() && strategy.add_names {
            for group in &ambiguities {
                self.try_add_names(strategy.add_given_names, group);
            }
            ambiguities = self.refresh()?;
        }
        if strategy.add_given_names == Some(GivenNameDisambiguationRule::ByCite)
            && !ambiguities.is_empty()
        {
            for group in &ambiguities {
                self.try_add_given_names(group);
            }
            ambiguities = self.refresh()?;
        }
        if !ambiguities.is_empty() && strategy.add_year_suffix {
            self.add_year_suffixes(&ambiguities);
            ambiguities = self.refresh()?;
        }
        for group in &ambiguities {
            for d in group {
                if let Some(&idx) = self.engine.index.get(&d.item)
                    && let Some(slot) = self.engine.disamb.get_mut(idx)
                {
                    slot.condition = true;
                }
            }
        }
        self.forget_changed();
        Ok(())
    }

    /// `refreshAmbiguities` with `refreshCitations`: the citations with a
    /// changed item render again with their earlier positions.
    fn refresh(&mut self) -> Result<Vec<Group>, EvalError> {
        let changed = self.forget_changed();
        for (citation, cached) in self.citations.iter().zip(&mut self.rendered) {
            if citation.items.iter().any(|i| {
                self.engine
                    .index
                    .get(&i.id)
                    .and_then(|&idx| changed.get(idx))
                    .copied()
                    .unwrap_or(false)
            }) {
                cached.items.clear();
                let items = citation.items.iter().zip(&cached.positions);
                for (place, (item, positions)) in items.enumerate() {
                    let analysis =
                        analyze_item(self.engine, self.cache, citation, item, positions, place)?;
                    cached
                        .items
                        .extend(analysis.map(|analysis| (item.kind, analysis)));
                }
            }
        }
        Ok(group_ambiguities(&self.rendered))
    }

    /// The references with changed disambiguation data. The cache forgets
    /// their evaluations.
    fn forget_changed(&mut self) -> Vec<bool> {
        let mut changed = Vec::with_capacity(self.states.len());
        for (n, (new, old)) in self.engine.disamb.iter().zip(&self.states).enumerate() {
            if new != old {
                self.cache.forget(n);
            }
            changed.push(new != old);
        }
        self.states = self.engine.disamb.clone();
        changed
    }

    fn set(&mut self, id: &str, f: impl FnOnce(&mut DisambiguationData)) {
        if let Some(&idx) = self.engine.index.get(id)
            && let Some(slot) = self.engine.disamb.get_mut(idx)
        {
            f(slot);
        }
    }

    /// `tryAddNames`. The key of an item stands for its first `n` names in
    /// the form of the rule: each step extends the key of the step before
    /// by one name, so a step costs one name for each item.
    fn try_add_names(
        &mut self,
        rule: Option<GivenNameDisambiguationRule>,
        group: &[Rc<DisambData>],
    ) {
        if rule == Some(GivenNameDisambiguationRule::ByCite) {
            self.try_add_given_names(group);
        }
        // Key 0 is the empty list of names.
        let mut remaining: Vec<(&DisambData, usize)> = group.iter().map(|d| (&**d, 0)).collect();
        let mut last_key = 0;
        let mut n = 1usize;
        loop {
            let max_names = remaining
                .iter()
                .map(|(d, _)| d.names.len())
                .max()
                .unwrap_or(0);
            if n > max_names {
                return;
            }
            let mut extended: Vec<(&mut usize, Name)> = remaining
                .iter_mut()
                .filter_map(|(d, key)| {
                    let name = d.names.get(n - 1)?;
                    Some((key, name_in_form(self.lang, rule, n - 1, name)))
                })
                .collect();
            extended.sort_cold();
            for same in extended.chunk_by_mut(|a, b| a == b) {
                last_key += 1;
                for (key, _) in same {
                    **key = last_key;
                }
            }
            let done = disambiguated(&remaining);
            if done.iter().any(|d| *d) {
                let count = i64::try_from(n).unwrap_or(i64::MAX);
                for (d, _) in &remaining {
                    let id = d.item.clone();
                    self.set(&id, |data| data.et_al_names = Some(count));
                }
                remaining = remaining
                    .into_iter()
                    .zip(done)
                    .filter(|(_, done)| !done)
                    .map(|(d, _)| d)
                    .collect();
            }
            n += 1;
        }
    }

    /// `tryAddGivenNames`: for each name position, the names that another
    /// name of the position shares the family name with get a hint.
    fn try_add_given_names(&mut self, group: &[Rc<DisambData>]) {
        let mut remaining: Vec<&str> = group.iter().map(|d| d.item.as_str()).collect();
        let longest = group.iter().map(|d| d.names.len()).max().unwrap_or(0);
        for position in 0..longest {
            if remaining.is_empty() {
                return;
            }
            // `transpose` drops the missing names; `zip` pairs the column
            // with the items by place.
            let column: Vec<&Name> = group.iter().filter_map(|d| d.names.get(position)).collect();
            let pairs: Vec<(&str, &Name)> = group
                .iter()
                .map(|d| d.item.as_str())
                .zip(column.iter().copied())
                .collect();
            let hinted = self.add_name_hints(&column, &pairs);
            remaining.retain(|id| !hinted.contains(id));
        }
    }

    /// `addNameHint` for each pair of a column.
    fn add_name_hints<'s>(&mut self, column: &[&Name], pairs: &[(&'s str, &Name)]) -> Vec<&'s str> {
        let col_initials: Vec<Option<String>> =
            column.iter().map(|n| initials(self.lang, n)).collect();
        let mut hinted: Vec<&'s str> = Vec::new();
        for ((item, name), init) in pairs.iter().zip(&col_initials) {
            let family = (&name.family, &name.non_dropping_particle);
            let mut same = 0usize;
            let mut fam_count = 0usize;
            for other in column {
                if (&other.family, &other.non_dropping_particle) == family {
                    fam_count += 1;
                }
                if *other == *name {
                    same += 1;
                }
            }
            if fam_count <= same {
                continue;
            }
            let initials_match = init.as_ref().is_some_and(|init| {
                column
                    .iter()
                    .zip(&col_initials)
                    .filter(|(other, other_init)| {
                        (&other.family, &other.non_dropping_particle) == family
                            && other_init.as_ref() == Some(init)
                    })
                    .count()
                    > same
            });
            let hint = if initials_match {
                NameHint::AddGivenName
            } else {
                NameHint::AddInitials
            };
            let name = (*name).clone();
            self.set(item, |data| {
                data.insert_name_hint(name, hint);
            });
            if !hinted.contains(item) {
                hinted.push(*item);
            }
        }
        hinted
    }

    /// `addYearSuffixes`: the items of each set of companion groups in the
    /// order of the bibliography, the groups in the order of upstream's set.
    fn add_year_suffixes(&mut self, groups: &[Group]) {
        let mut membership: Vec<(&Rc<DisambData>, Vec<usize>)> = Vec::new();
        for (n, group) in groups.iter().enumerate() {
            for d in group {
                if let Some((_, entry)) = membership.iter_mut().find(|(k, _)| *k == d) {
                    if entry.last() != Some(&n) {
                        entry.push(n);
                    }
                } else {
                    membership.push((d, vec![n]));
                }
            }
        }
        let keys = self.bib_sort_keys;
        let index = &self.engine.index;
        let key_of = |id: &str| {
            index
                .get(id)
                .and_then(|&i| keys.get(i))
                .map_or(&[][..], Vec::as_slice)
        };
        let mut companions: Vec<Group> = Vec::new();
        let mut done: Vec<&[usize]> = Vec::new();
        for (_, indices) in &membership {
            let slice = indices.as_slice();
            if done.contains(&slice) {
                continue;
            }
            done.push(slice);
            let mut list: Group = indices
                .iter()
                .filter_map(|n| groups.get(*n))
                .flatten()
                .cloned()
                .collect();
            list.sort_cold_by(|a, b| sort::compare_values(key_of(&a.item), key_of(&b.item)));
            companions.push(list);
        }
        companions.sort_cold();
        companions.dedup();
        for list in companions {
            for (suffix, d) in (1..).zip(&list) {
                self.set(&d.item, |data| data.year_suffix = Some(suffix));
            }
        }
    }
}

/// A name in the form that a given-name rule compares: the name at
/// `position` (0 for the first name) with all, some or none of its given
/// name.
fn name_in_form(
    lang: Option<&crate::lang::Lang>,
    rule: Option<GivenNameDisambiguationRule>,
    position: usize,
    name: &Name,
) -> Name {
    let without_given = || Name {
        given: None,
        ..name.clone()
    };
    let with_initials = || Name {
        given: name
            .given
            .as_deref()
            .map(|g| initialize_name(lang, true, false, "", g)),
        ..name.clone()
    };
    match rule {
        Some(GivenNameDisambiguationRule::AllNames | GivenNameDisambiguationRule::ByCite) => {
            name.clone()
        }
        Some(GivenNameDisambiguationRule::AllNamesWithInitials) => with_initials(),
        Some(GivenNameDisambiguationRule::PrimaryName) if position == 0 => name.clone(),
        Some(GivenNameDisambiguationRule::PrimaryNameWithInitials) if position == 0 => {
            with_initials()
        }
        Some(
            GivenNameDisambiguationRule::PrimaryName
            | GivenNameDisambiguationRule::PrimaryNameWithInitials,
        )
        | None => without_given(),
    }
}

/// `isDisambiguated` for each item: an item is disambiguated when each
/// other item with the same key (the same first names in the form of the
/// rule) is equal to it.
fn disambiguated(items: &[(&DisambData, usize)]) -> Vec<bool> {
    let max_key = items.iter().map(|&(_, k)| k).max().unwrap_or(0);
    let mut state: Vec<Option<(usize, bool)>> = vec![None; max_key + 1];
    for (n, &(d, key)) in items.iter().enumerate() {
        if let Some(slot) = state.get_mut(key) {
            match slot {
                None => *slot = Some((n, true)),
                Some((m, uniform)) => {
                    if items.get(*m).is_some_and(|&(first, _)| first != d) {
                        *uniform = false;
                    }
                }
            }
        }
    }
    items
        .iter()
        .map(|&(_, key)| state.get(key).copied().flatten().is_none_or(|(_, u)| u))
        .collect()
}

/// `subsequentAuthorSubstitutes`: an entry whose names match the names of
/// the entry before it shows the substitute text in their place.
pub(crate) fn subsequent_author_substitutes(
    text: &str,
    rule: SubsequentAuthorSubstituteRule,
    entries: &mut [Output],
    depth: usize,
) -> Result<(), EvalError> {
    let replacement = output::from_text(text);
    let no_names = Output::Null;
    let mut rest = entries;
    while let Some((x, after)) = rest.split_first_mut() {
        let names = get_names(x).unwrap_or((&[], &no_names));
        let mut matched = 0;
        for candidate in after.iter_mut() {
            if !replace_match(rule, &replacement, names, candidate, depth)? {
                break;
            }
            matched += 1;
        }
        rest = after.get_mut(matched..).unwrap_or_default();
    }
    Ok(())
}

/// The names and the rendered output of the first names of an entry.
type FirstNames<'x> = (&'x [Name], &'x Output);

/// `getNames`: the first names inside the first part of an entry.
fn get_names(x: &Output) -> Option<FirstNames<'_>> {
    let Output::Formatted(_, parts) = x else {
        return None;
    };
    let first = parts.first()?;
    universe(first).into_iter().find_map(|y| match y {
        Output::Tagged(Tag::Names { names, .. }, inner) => Some((names.as_slice(), &**inner)),
        _ => None,
    })
}

/// `replaceMatch` for one entry: true when the entry matches and changed.
fn replace_match(
    rule: SubsequentAuthorSubstituteRule,
    replacement: &[weavon_ast::Inline],
    first: FirstNames,
    z: &mut Output,
    depth: usize,
) -> Result<bool, EvalError> {
    let depth = depth.checked_sub(1).ok_or(EvalError::TooDeep)?;
    match z {
        Output::Tagged(Tag::Item { .. }, inner) => {
            replace_match(rule, replacement, first, inner, depth)
        }
        Output::Formatted(_, parts) if !parts.is_empty() => {
            replace_match(rule, replacement, first, &mut parts[0], depth)
        }
        Output::Tagged(Tag::Names { .. }, _) => replace_names(rule, replacement, first, z, depth),
        _ => Ok(false),
    }
}

/// `replaceMatch` at the names of an entry.
fn replace_names(
    rule: SubsequentAuthorSubstituteRule,
    replacement: &[weavon_ast::Inline],
    (names, raw): FirstNames,
    z: &mut Output,
    depth: usize,
) -> Result<bool, EvalError> {
    let Output::Tagged(Tag::Names { names: ns, .. }, r) = z else {
        return Ok(false);
    };
    let ns = ns.clone();
    let rule = if names.is_empty() {
        SubsequentAuthorSubstituteRule::CompleteAll
    } else {
        rule
    };
    let literal = || Output::Literal(replacement.to_vec());
    match rule {
        SubsequentAuthorSubstituteRule::CompleteAll => {
            let rendered_names = |x: &Output| -> Vec<String> {
                universe(x)
                    .into_iter()
                    .filter_map(|y| match y {
                        Output::Tagged(Tag::Name(_), o) => Some(output::output_to_text(o)),
                        _ => None,
                    })
                    .collect()
            };
            let (a, b) = (rendered_names(raw), rendered_names(r));
            let same = if a.is_empty() && b.is_empty() {
                output::output_to_text(r) == output::output_to_text(raw)
            } else {
                a == b
            };
            if !same {
                return Ok(false);
            }
            if ns.is_empty() {
                **r = literal();
            } else {
                let mut x = std::mem::replace(&mut **r, Output::Null);
                transform(&mut x, depth, &mut |y| {
                    if matches!(y, Output::Tagged(Tag::Name(_) | Tag::Term(_), _)) {
                        *y = Output::Null;
                    }
                })?;
                **r = match &mut x {
                    Output::Formatted(f, xs) => {
                        let mut xs = std::mem::take(xs);
                        xs.insert(0, literal());
                        Output::Formatted(std::mem::take(f), xs)
                    }
                    _ => literal(),
                };
            }
            Ok(true)
        }
        SubsequentAuthorSubstituteRule::CompleteEach => {
            if ns != names {
                return Ok(false);
            }
            transform(z, depth, &mut |y| {
                if let Output::Tagged(Tag::Name(n), inner) = y
                    && names.contains(&**n)
                {
                    **inner = literal();
                }
            })?;
            Ok(true)
        }
        SubsequentAuthorSubstituteRule::PartialEach
        | SubsequentAuthorSubstituteRule::PartialFirst => {
            let matches = ns.iter().zip(names).take_while(|(a, b)| a == b).count();
            if matches < 1 {
                return Ok(false);
            }
            let count = if rule == SubsequentAuthorSubstituteRule::PartialFirst {
                1
            } else {
                matches
            };
            // `foldr (transform . replaceName)`: the last name first.
            for target in ns.iter().take(count).rev() {
                transform(z, depth, &mut |y| {
                    if let Output::Tagged(Tag::Name(n), inner) = y
                        && **n == *target
                    {
                        **inner = literal();
                    }
                })?;
            }
            Ok(true)
        }
    }
}

/// `transform`: `f` on each part, the inner parts first.
pub(crate) fn transform(
    x: &mut Output,
    depth: usize,
    f: &mut dyn FnMut(&mut Output),
) -> Result<(), EvalError> {
    let depth = depth.checked_sub(1).ok_or(EvalError::TooDeep)?;
    for child in crate::eval::children_mut(x) {
        transform(child, depth, f)?;
    }
    f(x);
    Ok(())
}
