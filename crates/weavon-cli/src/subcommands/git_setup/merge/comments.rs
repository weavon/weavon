use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::{Range, RangeInclusive};

use weavon::ast::align::{
    Budget, Edit, MIN_SIMILARITY_PERCENT, SearchLimits, SpacelessTokens, add_words, myers,
};
use weavon::ast::walk::{Visitor, VisitorMut, Walkable, query_inlines, walk_inlines_mut, walk_mut};
use weavon::ast::{Block, Inline, Pandoc, Text};
use weavon::{BlockHash, hash_block};
use weavon_align::merge3;

use super::source::Side;

const START: &str = "comment-start";
const END: &str = "comment-end";
const ID: &str = "comment-id";

const SEARCH: SearchLimits = SearchLimits {
    max_edit_distance: 2_000,
    max_work: 1 << 26,
};

const MAX_CANDIDATES_PER_UNIT: usize = 16;
const MAX_ALIGNED_CELLS: usize = 1 << 20;

#[derive(Clone, PartialEq)]
pub(super) struct Comment {
    attributes: Vec<(Text, Text)>,
    pub(super) text: Vec<Inline>,
}

impl Comment {
    pub(super) fn field(&self, name: &str) -> Option<&str> {
        let field = self.attributes.iter().find(|(key, _)| key == name)?;
        Some(&field.1)
    }
}

pub(super) type Comments = HashMap<Text, Comment>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Marker {
    Start,
    End,
}

pub(super) fn marker(inline: &Inline) -> Option<(Marker, Text)> {
    let Inline::Span(span) = inline else {
        return None;
    };
    let kind = match span.0.classes.as_slice() {
        [class] if class == START => Marker::Start,
        [class] if class == END => Marker::End,
        _ => return None,
    };
    Some((kind, span.0.get(ID)?.into()))
}

fn set_id(marker: &mut Inline, id: Text) {
    if let Inline::Span(span) = marker {
        span.0.attributes = vec![(ID.into(), id)];
    }
}

pub(super) fn take(doc: &mut Pandoc) -> Comments {
    struct Take(Comments);
    impl VisitorMut for Take {
        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            if !inlines.iter().any(|inline| marker(inline).is_some()) {
                return;
            }
            for mut inline in std::mem::take(inlines) {
                let found = marker(&inline);
                let (Some((kind, id)), Inline::Span(span)) = (found, &mut inline) else {
                    inlines.push(inline);
                    continue;
                };
                let mut text = std::mem::take(&mut span.1);
                walk_mut(&mut text, &mut Unstyle);
                let mut attributes = std::mem::take(&mut span.0.attributes);
                attributes.retain(|(key, _)| key != ID);
                set_id(&mut inline, id.clone());
                inlines.push(inline);
                match kind {
                    Marker::Start => {
                        self.0.entry(id).or_insert(Comment { attributes, text });
                    }
                    // The reader puts an end into the end before it.
                    Marker::End => inlines.extend(text),
                }
            }
        }
    }
    let mut take = Take(Comments::new());
    walk_mut(doc, &mut take);
    take.0
}

/// Replaces a span that only names a Word style with its content, because the
/// file that a merge writes has its own styles in its comments.
struct Unstyle;

impl VisitorMut for Unstyle {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        if !inlines.iter().any(names_only_a_style) {
            return;
        }
        for inline in std::mem::take(inlines) {
            let parts = match inline {
                Inline::Span(span) if names_only_a_style(&inline) => span.1,
                inline => vec![inline],
            };
            for part in parts {
                match (inlines.last_mut(), part) {
                    (Some(Inline::Str(last)), Inline::Str(next)) => last.push_str(&next),
                    (_, part) => inlines.push(part),
                }
            }
        }
    }
}

fn names_only_a_style(inline: &Inline) -> bool {
    let Inline::Span(span) = inline else {
        return false;
    };
    let (attr, _) = &**span;
    attr.id.is_empty()
        && attr.classes.is_empty()
        && matches!(attr.attributes.as_slice(), [(key, _)] if key == "custom-style")
}

pub(super) fn put(doc: &mut Pandoc, comments: &Comments) {
    walk_inlines_mut(doc, |inline| {
        if let Some((Marker::Start, id)) = marker(inline)
            && let Some(comment) = comments.get(&id)
            && let Inline::Span(span) = inline
        {
            span.0.attributes.extend(comment.attributes.iter().cloned());
            span.1.clone_from(&comment.text);
        }
    });
}

#[derive(Clone, Copy)]
struct Place {
    unit: usize,
    offset: usize,
}

pub(super) struct Listed<'a> {
    pub(super) id: Text,
    comment: &'a Comment,
    text_hash: BlockHash,
    start: Place,
    end: Option<Place>,
}

#[derive(Default)]
struct Marked<'a> {
    units: Vec<String>,
    list: Vec<Listed<'a>>,
}

impl Marked<'_> {
    fn comments_by_unit(&self) -> HashMap<usize, UnitComments<'_>> {
        let mut by_unit = HashMap::<_, UnitComments<'_>>::new();
        for listed in &self.list {
            let place = (listed.start.offset, &*listed.comment.attributes);
            let comments = by_unit.entry(listed.start.unit).or_default();
            comments.places.insert(place);
            comments.texts.insert((place, listed.text_hash));
        }
        by_unit
    }
}

type PlaceAndAttributes<'a> = (usize, &'a [(Text, Text)]);

#[derive(Default, PartialEq)]
struct UnitComments<'a> {
    places: HashSet<PlaceAndAttributes<'a>>,
    texts: HashSet<(PlaceAndAttributes<'a>, BlockHash)>,
}

pub(super) fn listed<'a>(doc: &Pandoc, comments: &'a Comments) -> Vec<Listed<'a>> {
    marked(doc, comments).list
}

fn marked<'a>(doc: &Pandoc, comments: &'a Comments) -> Marked<'a> {
    #[derive(Default)]
    struct Read {
        text: String,
        markers: Vec<(Marker, Text, usize)>,
    }
    impl Visitor for Read {
        fn inline(&mut self, inline: &Inline) {
            match (marker(inline), inline) {
                (Some((kind, id)), _) => self.markers.push((kind, id, self.text.len())),
                (None, Inline::Str(text)) => self.text.push_str(text),
                (None, _) => self.text.push(' '),
            }
        }

        fn block(&mut self, _: &Block) {
            self.text.push('\n');
        }
    }
    let mut marked = Marked::default();
    let mut open = HashMap::new();
    let values = doc.meta.0.values().map(|value| value as &dyn Walkable);
    let blocks = doc.blocks.iter().map(|block| block as &dyn Walkable);
    for (unit, part) in values.chain(blocks).enumerate() {
        let mut read = Read::default();
        part.query(&mut read);
        let list = &mut marked.list;
        for (kind, id, offset) in read.markers {
            let place = Place { unit, offset };
            if kind == Marker::End {
                if let Some(listed) = open.remove(&id).and_then(|at: usize| list.get_mut(at)) {
                    listed.end = Some(place);
                }
            } else if let Some(comment) = comments.get(&id) {
                open.insert(id.clone(), list.len());
                list.push(Listed {
                    id,
                    comment,
                    text_hash: hash_block(&Block::Plain(comment.text.clone())),
                    start: place,
                    end: None,
                });
            }
        }
        marked.units.push(read.text);
    }
    marked
}

fn tokens(text: &str) -> Vec<&str> {
    let is_other = |c: char| !c.is_alphanumeric();
    let mut tokens = Vec::new();
    for run in text.split_inclusive(is_other) {
        let word = run.trim_end_matches(is_other);
        tokens.extend(SpacelessTokens::new(word));
        tokens.extend(run.strip_prefix(word).filter(|other| !other.is_empty()));
    }
    tokens
}

#[derive(Clone, Copy)]
struct Part {
    len: usize,
    is_word: bool,
}

struct Kept {
    old: usize,
    new: usize,
    len: usize,
    has_word: bool,
}

struct TextMap {
    new_len: usize,
    kept: Vec<Kept>,
}

impl TextMap {
    fn new<T: PartialEq>(old: &[T], new: &[T], part: impl Fn(&T) -> Part) -> Option<Self> {
        let mut go = || true;
        let mut budget = Budget::new(SEARCH.max_work, &mut go);
        let same = |x: usize, y: usize| old.get(x) == new.get(y);
        let edits = myers(old.len(), new.len(), SEARCH, &mut budget, same)?;
        let [mut old_parts, mut new_parts] = [old, new].map(|parts| parts.iter().map(&part));
        let (mut old_len, mut new_len) = (0, 0);
        let mut kept: Vec<Kept> = Vec::new();
        let [mut old_non_words, mut new_non_words] = [Vec::new(), Vec::new()];
        for edit in edits {
            let old_part = (edit != Edit::New).then(|| old_parts.next()).flatten();
            let new_part = (edit != Edit::Old).then(|| new_parts.next()).flatten();
            if let (Some(part), Some(_)) = (old_part, new_part) {
                match kept.last_mut() {
                    Some(last)
                        if (last.old + last.len, last.new + last.len) == (old_len, new_len) =>
                    {
                        last.len += part.len;
                        last.has_word |= part.is_word;
                    }
                    _ => kept.push(Kept {
                        old: old_len,
                        new: new_len,
                        len: part.len,
                        has_word: part.is_word,
                    }),
                }
            }
            for (part, len, non_words) in [
                (old_part, &mut old_len, &mut old_non_words),
                (new_part, &mut new_len, &mut new_non_words),
            ] {
                non_words.extend(part.filter(|part| !part.is_word).map(|_| *len));
                *len += part.map_or(0, |part| part.len);
            }
        }
        let kept =
            without_loose_non_words(kept, [&old_non_words, &new_non_words], [old_len, new_len]);
        Some(Self { new_len, kept })
    }

    fn kept_around(&self, old: usize) -> [Option<&Kept>; 2] {
        let before = self.kept.partition_point(|kept| kept.old < old);
        let after = self.kept.partition_point(|kept| kept.old + kept.len <= old);
        let before = before.checked_sub(1).and_then(|at| self.kept.get(at));
        [before, self.kept.get(after)]
    }

    fn possible_places(&self, old: usize) -> RangeInclusive<usize> {
        let [before, after] = self.kept_around(old);
        let first = before.map_or(0, |kept| kept.new + (old - kept.old).min(kept.len));
        let last = after.map_or(self.new_len, |kept| kept.new + old.saturating_sub(kept.old));
        first..=last
    }

    /// A comment stays on its words that are in the new text, and covers the
    /// text that takes the place of the other words.
    fn place(&self, kind: Marker, old: usize) -> usize {
        let [before, after] = self.kept_around(old);
        let is_kept = match kind {
            Marker::Start => after.is_some_and(|kept| kept.old <= old),
            Marker::End => before.is_some_and(|kept| old <= kept.old + kept.len),
        };
        let places = self.possible_places(old);
        match (kind, is_kept) {
            (Marker::Start, true) | (Marker::End, false) => *places.end(),
            (Marker::Start, false) | (Marker::End, true) => *places.start(),
        }
    }
}

/// Between two kept words, a space is the same space only when each text has
/// the same spaces and the same punctuation there.
fn without_loose_non_words(
    kept: Vec<Kept>,
    non_words: [&[usize]; 2],
    lens: [usize; 2],
) -> Vec<Kept> {
    let count = |non_words: &[usize], places: Range<usize>| {
        let before = |place| non_words.partition_point(|at| *at < place);
        before(places.end) - before(places.start)
    };
    let [old_non_words, new_non_words] = non_words;
    let [old, new] = lens;
    let last = Kept {
        old,
        new,
        len: 0,
        has_word: true,
    };
    let mut words = Vec::new();
    let mut loose = Vec::new();
    let mut end = (0, 0);
    for kept in kept.into_iter().chain([last]) {
        if !kept.has_word {
            loose.push(kept);
            continue;
        }
        let in_loose = |loose: &Kept| count(old_non_words, loose.old..loose.old + loose.len);
        let same: usize = loose.iter().map(in_loose).sum();
        let old_and_new = [
            count(old_non_words, end.0..kept.old),
            count(new_non_words, end.1..kept.new),
        ];
        if old_and_new == [same; 2] {
            words.append(&mut loose);
        }
        loose.clear();
        end = (kept.old + kept.len, kept.new + kept.len);
        words.push(kept);
    }
    words
}

struct UnitMap {
    unit: usize,
    text: TextMap,
}

type UnitPairs = Vec<(usize, usize)>;

/// A repeated text has more than one possible partner. The unique texts in the
/// same order in both documents limit the choice.
fn same_units(old: &Marked<'_>, new: &Marked<'_>, unique: &HashMap<usize, usize>) -> UnitPairs {
    let mut olds: Vec<_> = unique.iter().map(|(x, y)| (*x, *y)).collect();
    olds.sort_unstable();
    let mut news: Vec<_> = unique.values().collect();
    news.sort_unstable();
    let mut go = || true;
    let mut budget = Budget::new(SEARCH.max_work, &mut go);
    let is_pair = |x: usize, y: usize| olds.get(x).map(|(_, y)| y) == news.get(y).copied();
    let edits = myers(olds.len(), news.len(), SEARCH, &mut budget, is_pair);
    let mut rest = olds.iter().copied();
    let sure = edits.into_iter().flatten().filter_map(|edit| {
        let pair = (edit != Edit::New).then(|| rest.next()).flatten();
        pair.filter(|_| edit == Edit::Same)
    });
    let same = |x: usize, y: usize| old.units.get(x) == new.units.get(y);
    let [old_comments, new_comments] = [old, new].map(Marked::comments_by_unit);
    let kept_comments = |x, y| match (old_comments.get(&x), new_comments.get(&y)) {
        (old, new) if old == new => 2,
        (Some(old), Some(new)) => usize::from(!old.places.is_disjoint(&new.places)),
        _ => 0,
    };
    let mut found = Vec::new();
    let mut start = (0, 0);
    for (x, y) in sure.chain([(old.units.len(), new.units.len())]) {
        found.extend(best_pairs([start.0..x, start.1..y], same, kept_comments));
        found.push((x, y));
        start = (x + 1, y + 1);
    }
    found.pop();
    found
}

fn best_pairs(
    [olds, news]: [Range<usize>; 2],
    same: impl Fn(usize, usize) -> bool,
    score: impl Fn(usize, usize) -> usize,
) -> UnitPairs {
    let width = news.len() + 1;
    if olds.len() * width > MAX_ALIGNED_CELLS {
        return Vec::new();
    }
    let mut best_from = vec![(0, 0); (olds.len() + 1) * width];
    let place = |x: usize, y: usize| (x - olds.start) * width + y - news.start;
    let value = |best: &[_], x, y| best.get(place(x, y)).copied().unwrap_or_default();
    let with_pair = |best: &[_], x, y| {
        let (pairs, sum) = value(best, x + 1, y + 1);
        same(x, y).then(|| (pairs + 1, sum + score(x, y)))
    };
    for x in olds.clone().rev() {
        for y in news.clone().rev() {
            let without = value(&best_from, x + 1, y).max(value(&best_from, x, y + 1));
            let found = with_pair(&best_from, x, y).map_or(without, |pair| pair.max(without));
            if let Some(best) = best_from.get_mut(place(x, y)) {
                *best = found;
            }
        }
    }
    let mut pairs = Vec::new();
    let (mut x, mut y) = (olds.start, news.start);
    while x < olds.end && y < news.end {
        let now = Some(value(&best_from, x, y));
        if with_pair(&best_from, x, y) == now {
            pairs.push((x, y));
            (x, y) = (x + 1, y + 1);
        } else if Some(value(&best_from, x + 1, y)) == now {
            x += 1;
        } else {
            y += 1;
        }
    }
    pairs
}

fn unit_maps(old: &Marked<'_>, new: &Marked<'_>) -> HashMap<usize, UnitMap> {
    let [old_places, new_places] = [old, new].map(|marked| {
        let mut places = HashMap::new();
        for (at, text) in marked.units.iter().enumerate() {
            let place = places.entry(text);
            place.and_modify(|at| *at = None).or_insert(Some(at));
        }
        places
    });
    let unique = old_places.into_iter();
    let unique = unique.filter_map(|(text, at)| Some((at?, (*new_places.get(text)?)?)));
    let unique: HashMap<_, _> = unique.collect();
    let places = old.list.iter().flat_map(|old| [Some(old.start), old.end]);
    let marked: HashSet<_> = places.flatten().map(|place| place.unit).collect();
    let same = same_units(old, new, &unique);
    // A text that occurs one time in each document keeps its pair when a branch
    // moves it.
    let mut found: HashMap<_, _> = same.iter().copied().chain(unique).collect();
    let used: HashSet<_> = found.values().copied().collect();
    let mut olds: Vec<_> = (0..old.units.len()).collect();
    olds.retain(|at| !found.contains_key(at));
    let mut news: Vec<_> = (0..new.units.len()).collect();
    news.retain(|unit| !used.contains(unit));
    found.extend(similar_units([(old, &olds), (new, &news)], &same));
    let used: HashSet<_> = found.values().copied().collect();
    news.retain(|unit| !used.contains(unit));
    olds.retain(|at| marked.contains(at) && !found.contains_key(at));
    for at in olds {
        // A new text between the same neighbours takes the place of the old one.
        let first = match at.checked_sub(1) {
            Some(before) => found.get(&before).map(|before| before + 1),
            None => Some(0),
        };
        let last = match at + 1 == old.units.len() {
            true => new.units.len().checked_sub(1),
            false => found.get(&(at + 1)).and_then(|after| after.checked_sub(1)),
        };
        found.extend(
            first
                .filter(|unit| last == Some(*unit) && news.contains(unit))
                .map(|unit| (at, unit)),
        );
    }
    let maps = found.into_iter().filter(|(at, _)| marked.contains(at));
    let maps = maps.filter_map(|(at, unit)| {
        let [old, new] = [old.units.get(at)?, new.units.get(unit)?].map(|text| tokens(text));
        let text = TextMap::new(&old, &new, |token| Part {
            len: token.len(),
            is_word: token.contains(char::is_alphanumeric),
        })?;
        Some((at, UnitMap { unit, text }))
    });
    maps.collect()
}

fn similar_units(units: [(&Marked<'_>, &[usize]); 2], same: &UnitPairs) -> UnitPairs {
    let [olds, news] = units.map(|(marked, units)| {
        let words = units.iter().filter_map(|&at| {
            let mut words = HashSet::new();
            add_words(marked.units.get(at)?, |word| {
                words.insert(word);
            });
            Some((at, words))
        });
        words.collect::<Vec<_>>()
    });
    let mut with_word = HashMap::<u64, Vec<usize>>::new();
    for (place, (_, words)) in news.iter().enumerate() {
        for word in words {
            with_word.entry(*word).or_default().push(place);
        }
    }
    let mut work = SEARCH.max_work;
    let mut similar = Vec::new();
    for (place, (at, words)) in olds.iter().enumerate() {
        let same_before = same.partition_point(|(old, _)| old < at);
        let mut common = vec![0; news.len()];
        work = work.saturating_sub(news.len());
        for places in words.iter().filter_map(|word| with_word.get(word)) {
            work = work.saturating_sub(places.len());
            for &place in places {
                if let Some(count) = common.get_mut(place) {
                    *count += 1;
                }
            }
        }
        if work == 0 {
            break;
        }
        let near = common.iter().zip(&news).enumerate();
        let near = near.filter_map(|(new_place, (common, (unit, new_words)))| {
            let crosses_same = same.partition_point(|(_, new)| new < unit) != same_before;
            if crosses_same {
                return None;
            }
            let percent = 200 * common / (words.len() + new_words.len()).max(1);
            let distance = place.abs_diff(new_place);
            let is_similar = percent >= MIN_SIMILARITY_PERCENT;
            is_similar.then_some((Reverse(percent), distance, place, new_place))
        });
        let mut near: Vec<_> = near.collect();
        near.sort_unstable();
        near.truncate(MAX_CANDIDATES_PER_UNIT);
        similar.extend(near);
    }
    similar.sort_unstable();
    let [mut used_old, mut used_new] = [HashSet::new(), HashSet::new()];
    let pairs = similar.into_iter().filter_map(|(_, _, old, new)| {
        let is_free = !used_old.contains(&old) && !used_new.contains(&new);
        (is_free && used_old.insert(old) && used_new.insert(new)).then_some(())?;
        Some((olds.get(old)?.0, news.get(new)?.0))
    });
    pairs.collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Fit {
    SamePlaceAndComment,
    SamePlace,
    NearPlaceAndSameComment,
}

const ANY_FIT: [Fit; 3] = [
    Fit::SamePlaceAndComment,
    Fit::SamePlace,
    Fit::NearPlaceAndSameComment,
];

/// Two equal comments on different words are two comments, so a comment needs
/// a fitting place in each case.
fn pairs(old: &Marked<'_>, new: &Marked<'_>, fits: &[Fit]) -> Vec<Option<usize>> {
    let maps = unit_maps(old, new);
    let mut places = vec![None; old.list.len()];
    let mut used = HashSet::new();
    let mut work = SEARCH.max_work;
    for &fit in fits {
        let looks = |listed: &Listed<'_>| (fit != Fit::SamePlace).then_some(listed.text_hash);
        let mut free = HashMap::<_, BTreeSet<_>>::new();
        let news = new.list.iter().enumerate();
        for (at, new) in news.filter(|(at, _)| !used.contains(at)) {
            let units = (new.start.unit, new.end.map(|end| end.unit));
            let free = free.entry((units, &new.comment.attributes, looks(new)));
            let end = new.end.map_or(0, |end| end.offset);
            free.or_default().insert((new.start.offset, end, at));
        }
        let fitting = |kind: Marker, old: Place| {
            let map = maps.get(&old.unit)?;
            let offsets = match fit {
                Fit::NearPlaceAndSameComment => map.text.possible_places(old.offset),
                Fit::SamePlaceAndComment | Fit::SamePlace => {
                    let offset = map.text.place(kind, old.offset);
                    offset..=offset
                }
            };
            Some((map.unit, offsets))
        };
        let olds = places.iter_mut().zip(&old.list);
        for (place, old) in olds.filter(|(place, _)| place.is_none()) {
            let Some((unit, starts)) = fitting(Marker::Start, old.start) else {
                continue;
            };
            let end = old.end.map(|end| fitting(Marker::End, end));
            let (end_unit, ends) = match end {
                Some(Some((unit, ends))) => (Some(unit), ends),
                Some(None) => continue,
                None => (None, 0..=0),
            };
            let key = ((unit, end_unit), &old.comment.attributes, looks(old));
            let Some(free) = free.get_mut(&key) else {
                continue;
            };
            let first = (*starts.start(), *ends.start(), 0);
            let last = (*starts.end(), *ends.end(), usize::MAX);
            let mut looked_at = 0;
            let near = free.range(first..=last).take(work);
            let mut near = near.inspect(|_| looked_at += 1);
            let found = near.find(|(_, end, _)| ends.contains(end)).copied();
            work -= looked_at;
            if let Some(found) = found {
                free.remove(&found);
                used.insert(found.2);
                *place = Some(found.2);
            }
        }
    }
    places
}

type PlaceInBase = Option<(usize, usize)>;

fn places_in(base: &Marked<'_>, marked: &Marked<'_>) -> HashMap<Text, [PlaceInBase; 2]> {
    let maps = unit_maps(marked, base);
    let place = |kind: Marker, place: Place| {
        let map = maps.get(&place.unit)?;
        Some((map.unit, map.text.place(kind, place.offset)))
    };
    let places = marked.list.iter().map(|listed| {
        let start = place(Marker::Start, listed.start);
        let end = listed.end.and_then(|end| place(Marker::End, end));
        (listed.id.clone(), [start, end])
    });
    places.collect()
}

struct FreeIds(u64);

impl FreeIds {
    fn new(used: &[&Comments]) -> Self {
        let ids = used.iter().flat_map(|comments| comments.keys());
        let last = ids.filter_map(|id| id.parse::<u32>().ok()).max();
        Self(last.map_or(0, |id| u64::from(id) + 1))
    }

    fn take(&mut self) -> Text {
        let id = self.0;
        self.0 += 1;
        id.to_string().into()
    }
}

type NewIds = HashMap<Text, Text>;

fn new_ids(
    new: &Marked<'_>,
    known: &Marked<'_>,
    ids: &mut FreeIds,
    fits: &[Fit],
    is_same: impl Fn(&Listed<'_>, &Listed<'_>) -> bool,
) -> NewIds {
    let places = pairs(new, known, fits).into_iter();
    let new_ids = places.zip(&new.list).map(|(place, new)| {
        let same = place.and_then(|at| known.list.get(at));
        let same = same.filter(|known| known.comment == new.comment && is_same(new, known));
        let name = same.map_or_else(|| ids.take(), |known| known.id.clone());
        (new.id.clone(), name)
    });
    new_ids.collect()
}

fn rename(doc: &mut Pandoc, comments: &mut Comments, new_ids: &NewIds) {
    walk_inlines_mut(doc, |inline| {
        if let Some((_, id)) = marker(inline)
            && let Some(name) = new_ids.get(&id)
        {
            set_id(inline, name.clone());
        }
    });
    let old = std::mem::take(comments).into_iter();
    comments.extend(old.map(|(id, comment)| (new_ids.get(&id).cloned().unwrap_or(id), comment)));
}

/// Word numbers the comments again when it saves a file, so a number names
/// different comments in two files.
#[cold]
#[inline(never)]
pub(super) fn align(base: Option<&mut Side>, ours: &Side, theirs: &mut Side) -> bool {
    let empty = Comments::new();
    let base_comments = base.as_ref().map_or(&empty, |base| &base.comments);
    let mut ids = FreeIds::new(&[base_comments, &ours.comments, &theirs.comments]);
    let old = base
        .as_ref()
        .map_or_else(Marked::default, |base| marked(&base.doc, &base.comments));
    let mut our_marked = marked(&ours.doc, &ours.comments);
    let mut their_marked = marked(&theirs.doc, &theirs.comments);
    let places =
        pairs(&old, &our_marked, &ANY_FIT)
            .into_iter()
            .zip(pairs(&old, &their_marked, &ANY_FIT));
    let (mut base_ids, mut their_ids) = (NewIds::new(), NewIds::new());
    let mut both_changed = false;
    for (old, (our, their)) in old.list.iter().zip(places) {
        let mut our = our.and_then(|at| our_marked.list.get(at));
        let mut their = their.and_then(|at| their_marked.list.get(at));
        let [old_text, our_text, their_text] =
            [Some(old), our, their].map(|side| side.map(|side| &side.comment.text));
        if our_text != old_text && their_text != old_text && our_text != their_text {
            both_changed |= our.is_some() && their.is_some();
            (our, their) = (None, None);
        }
        let name = our.map_or_else(|| ids.take(), |our| our.id.clone());
        if let Some(their) = their {
            their_ids.insert(their.id.clone(), name.clone());
        }
        base_ids.insert(old.id.clone(), name);
    }
    let known: HashSet<_> = base_ids.values().collect();
    our_marked.list.retain(|our| !known.contains(&our.id));
    let their_list = &mut their_marked.list;
    their_list.retain(|their| !their_ids.contains_key(&their.id));
    // A repeated word can have two places in the text of the other branch.
    let [our_places, their_places] =
        [&our_marked, &their_marked].map(|marked| places_in(&old, marked));
    let has_same_place_in_base = |their: &Listed<'_>, our: &Listed<'_>| {
        their_places.get(&their.id) == our_places.get(&our.id)
    };
    let fits = [Fit::SamePlaceAndComment];
    their_ids.extend(new_ids(
        &their_marked,
        &our_marked,
        &mut ids,
        &fits,
        has_same_place_in_base,
    ));
    if let Some(base) = base {
        rename(&mut base.doc, &mut base.comments, &base_ids);
    }
    theirs.change(|doc, comments| rename(doc, comments, &their_ids));
    both_changed
}

#[cold]
#[inline(never)]
pub(super) fn merge(base: &Comments, ours: &Comments, theirs: &Comments) -> Comments {
    let mut merged = ours.clone();
    for (id, comment) in theirs {
        if ours.get(id).is_none_or(|ours| base.get(id) == Some(ours)) {
            merged.insert(id.clone(), comment.clone());
        }
    }
    merged
}

pub(super) enum Settled {
    Text(Vec<Inline>),
    Conflict {
        starts: Vec<Inline>,
        ends: Vec<Inline>,
    },
}

#[cold]
#[inline(never)]
pub(super) fn settle(
    ours: &mut Vec<Inline>,
    base: &mut Vec<Inline>,
    theirs: &mut Vec<Inline>,
) -> Settled {
    let [mut our_markers, base_markers, mut their_markers] =
        [&mut *ours, &mut *base, &mut *theirs].map(take_markers);
    let ids = |markers: &[(usize, Inline)]| -> HashSet<_> {
        markers.iter().map(|(_, inline)| marker(inline)).collect()
    };
    let (our_ids, base_ids) = (ids(&our_markers), ids(&base_markers));
    let their_ids = ids(&their_markers);
    our_markers.retain(|(_, inline)| {
        let id = marker(inline);
        !base_ids.contains(&id) || their_ids.contains(&id)
    });
    their_markers.retain(|(_, inline)| {
        let id = marker(inline);
        !base_ids.contains(&id) && !our_ids.contains(&id)
    });
    let merged;
    let text = if theirs == base || theirs == ours {
        &*ours
    } else if ours == base {
        &*theirs
    } else if let Some(text) = merge_texts([base, ours, theirs]) {
        merged = text;
        &merged
    } else {
        let markers = our_markers.into_iter().chain(their_markers);
        let is_start =
            |inline: &Inline| marker(inline).is_some_and(|(kind, _)| kind == Marker::Start);
        let (starts, ends) = markers
            .map(|(_, inline)| inline)
            .partition(|inline| is_start(inline));
        join_texts(ours);
        join_texts(theirs);
        return Settled::Conflict { starts, ends };
    };
    let mut markers = vec![Vec::new(); text.len() + 1];
    for (side, old) in [(our_markers, &*ours), (their_markers, &*theirs)] {
        let map = TextMap::new(old, text, |inline| Part {
            len: 1,
            is_word: is_word(inline),
        });
        let mut starts = HashMap::new();
        for (at, inline) in side {
            let Some((kind, id)) = marker(&inline) else {
                continue;
            };
            let all = match kind {
                Marker::Start => 0,
                Marker::End => text.len(),
            };
            let mut place = map.as_ref().map_or(all, |map| map.place(kind, at));
            // Both markers of a comment can be at one place.
            if kind == Marker::Start {
                starts.insert(id, place);
            } else if let Some(start) = starts.get(&id) {
                place = place.max(*start);
            }
            if let Some(place) = markers.get_mut(place) {
                place.push(inline);
            }
        }
    }
    let mut settled = Vec::new();
    for (at, markers) in markers.into_iter().enumerate() {
        settled.extend(markers);
        settled.extend(text.get(at).cloned());
    }
    join_texts(&mut settled);
    Settled::Text(settled)
}

/// Markers next to two changes can make one conflict of the two changes.
fn merge_texts(texts: [&[Inline]; 3]) -> Option<Vec<Inline>> {
    let [base, ours, theirs] = texts.map(|text| {
        let mut text = text.to_vec();
        join_texts(&mut text);
        Pandoc {
            blocks: vec![Block::Plain(text)],
            ..Pandoc::default()
        }
    });
    let options = merge3::MergeOptions::default();
    let merged = merge3::merge(&base, &ours, &theirs, &options, &mut || true).ok()?;
    let is_clean = merged.is_clean();
    match <[Block; 1]>::try_from(merged.document.blocks) {
        Ok([Block::Plain(text)]) if is_clean => {
            Some(text.into_iter().flat_map(split_text).collect())
        }
        _ => None,
    }
}

fn is_word(inline: &Inline) -> bool {
    match inline {
        Inline::Str(text) => text.contains(char::is_alphanumeric),
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => false,
        _ => true,
    }
}

fn join_texts(inlines: &mut Vec<Inline>) {
    inlines.dedup_by(|next, text| match (next, text) {
        (Inline::Str(next), Inline::Str(text)) => {
            text.push_str(next);
            true
        }
        _ => false,
    });
}

fn split_text(inline: Inline) -> Vec<Inline> {
    match inline {
        Inline::Str(text) => {
            let parts = tokens(&text).into_iter();
            parts.map(|part| Inline::Str(part.into())).collect()
        }
        inline => vec![inline],
    }
}

/// The text that stays has one part for each word.
fn take_markers(inlines: &mut Vec<Inline>) -> Vec<(usize, Inline)> {
    struct Nested(Vec<Inline>);
    impl VisitorMut for Nested {
        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            let markers = inlines.extract_if(.., |inline| marker(inline).is_some());
            self.0.extend(markers);
            join_texts(inlines);
        }
    }
    let mut markers = Vec::new();
    for mut inline in std::mem::take(inlines) {
        if marker(&inline).is_some() {
            markers.push((inlines.len(), inline));
            continue;
        }
        let mut nested = Nested(Vec::new());
        inline.walk_mut(&mut nested);
        for inline in nested.0 {
            let is_end = marker(&inline).is_some_and(|(kind, _)| kind == Marker::End);
            markers.push((inlines.len() + usize::from(is_end), inline));
        }
        inlines.extend(split_text(inline));
    }
    markers
}

#[cold]
#[inline(never)]
pub(super) fn separate(doc: &mut Pandoc, comments: &mut Comments) {
    let mut ids = FreeIds::new(&[comments]);
    let mut counts = HashMap::<_, usize>::new();
    let mut names = HashMap::new();
    walk_inlines_mut(doc, |inline| {
        let Some((kind, id)) = marker(inline) else {
            return;
        };
        let count = counts.entry((kind, id.clone())).or_default();
        *count += 1;
        if *count > 1 {
            let name: &mut Text = names
                .entry((id.clone(), *count))
                .or_insert_with(|| ids.take());
            if let Some(comment) = comments.get(&id).cloned() {
                comments.insert(name.clone(), comment);
            }
            set_id(inline, name.clone());
        }
    });
}

pub(super) fn drop_deleted(doc: &Pandoc, comments: &mut Comments) {
    let list = listed(doc, comments).into_iter();
    let used: HashSet<_> = list.map(|listed| listed.id).collect();
    comments.retain(|id, _| used.contains(id));
}

#[cold]
#[inline(never)]
pub(super) fn use_ids_of(
    doc: &mut Pandoc,
    comments: &mut Comments,
    ours: &HashSet<Text>,
    file: &Side,
) {
    let mut ids = FreeIds::new(&[comments, &file.comments]);
    let [new, known] =
        [marked(doc, comments), marked(&file.doc, &file.comments)].map(|mut marked| {
            marked.list.retain(|listed| !ours.contains(&listed.id));
            marked
        });
    let new_ids = new_ids(&new, &known, &mut ids, &ANY_FIT, |_, _| true);
    rename(doc, comments, &new_ids);
}

pub(super) fn has_change<T: Walkable + ?Sized>(
    node: &T,
    comments: &Comments,
    file: &Comments,
) -> bool {
    let mut has_change = false;
    query_inlines(node, |inline| {
        if let Some((Marker::Start, id)) = marker(inline) {
            has_change |= comments.get(&id) != file.get(&id);
        }
    });
    has_change
}

pub(super) fn changed_texts<'a>(
    doc: &Pandoc,
    comments: &'a Comments,
    file: &'a Comments,
) -> Vec<(&'a [Inline], &'a [Inline])> {
    let list = listed(doc, comments).into_iter();
    let texts = list.filter_map(|new| Some((&*file.get(&new.id)?.text, &*new.comment.text)));
    texts.filter(|(old, new)| old != new).collect()
}

pub(super) fn are_those_of(doc: &Pandoc, comments: &Comments, file: &Side) -> bool {
    let [merged, file] = [marked(doc, comments), marked(&file.doc, &file.comments)];
    let mut places = pairs(&merged, &file, &ANY_FIT)
        .into_iter()
        .zip(&merged.list);
    merged.list.len() == file.list.len()
        && places.all(|(place, merged)| {
            let found = place.and_then(|at| file.list.get(at));
            found.is_some_and(|found| found.comment == merged.comment)
        })
}
