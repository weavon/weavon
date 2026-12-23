use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use weavon::ast::walk::{Visitor, VisitorMut, Walkable, query_inlines, walk_inlines_mut, walk_mut};
use weavon::ast::{Block, Inline, Pandoc, Text};
use weavon::shared::stringify;

use super::source::Side;

const START: &str = "comment-start";
const END: &str = "comment-end";
const ID: &str = "comment-id";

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
                let text = std::mem::take(&mut span.1);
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

/// A block or a metadata value of a document.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Unit {
    text_hash: u64,
    equal_units_before: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Place {
    unit: Unit,
    offset: usize,
}

pub(super) struct Listed<'a> {
    pub(super) id: Text,
    comment: &'a Comment,
    start: Place,
    end: Option<Place>,
    start_unit_text: Rc<str>,
    equal_count: usize,
}

impl Listed<'_> {
    fn places(&self) -> (Place, Option<Place>) {
        (self.start, self.end)
    }

    fn next_text(&self) -> String {
        let text = self.start_unit_text.get(self.start.offset..);
        text.unwrap_or_default().chars().take(16).collect()
    }

    fn before_words_after(&self) -> Option<(&str, &str, &str)> {
        let end = self.end.filter(|end| end.unit == self.start.unit)?;
        let (start, end) = (self.start.offset, end.offset);
        let text = &self.start_unit_text;
        Some((text.get(..start)?, text.get(start..end)?, text.get(end..)?))
    }

    fn has_words_and_a_side_of(&self, other: &Self) -> bool {
        match (self.before_words_after(), other.before_words_after()) {
            (Some((before, words, after)), Some((other_before, other_words, other_after))) => {
                words == other_words && (before == other_before || after == other_after)
            }
            _ => false,
        }
    }

    fn is_same_comment(&self, other: &Self) -> bool {
        let is_unique = self.equal_count == 1 && other.equal_count == 1;
        self.places() == other.places() || is_unique && self.has_words_and_a_side_of(other)
    }
}

pub(super) fn listed<'a>(doc: &Pandoc, comments: &'a Comments) -> Vec<Listed<'a>> {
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
    let mut list: Vec<Listed<'_>> = Vec::new();
    let mut open = HashMap::new();
    let mut counts = HashMap::<_, usize>::new();
    let values = doc.meta.0.values().map(|value| value as &dyn Walkable);
    let blocks = doc.blocks.iter().map(|block| block as &dyn Walkable);
    for part in values.chain(blocks) {
        let mut read = Read::default();
        part.query(&mut read);
        let mut hasher = DefaultHasher::new();
        read.text.hash(&mut hasher);
        let text_hash = hasher.finish();
        let count = counts.entry(text_hash).or_default();
        let unit = Unit {
            text_hash,
            equal_units_before: *count,
        };
        *count += 1;
        let text: Rc<str> = read.text.into();
        for (kind, id, offset) in read.markers {
            let place = Place { unit, offset };
            if kind == Marker::End {
                if let Some(comment) = open.remove(&id).and_then(|at: usize| list.get_mut(at)) {
                    comment.end = Some(place);
                }
            } else if let Some(comment) = comments.get(&id) {
                open.insert(id.clone(), list.len());
                list.push(Listed {
                    id,
                    comment,
                    start: place,
                    end: None,
                    start_unit_text: Rc::clone(&text),
                    equal_count: 1,
                });
            }
        }
    }
    let content = |comment: &Comment| (comment.attributes.clone(), stringify(&comment.text));
    let mut counts = HashMap::<_, usize>::new();
    for listed in &list {
        *counts.entry(content(listed.comment)).or_default() += 1;
    }
    for listed in &mut list {
        listed.equal_count = counts.get(&content(listed.comment)).copied().unwrap_or(1);
    }
    list
}

#[derive(Clone, Copy)]
enum MatchBy {
    Place,
    NextText,
    Text,
    DateOrId,
}

fn pairs(old: &[Listed<'_>], new: &[Listed<'_>]) -> Vec<Option<usize>> {
    let key = |listed: &Listed<'_>, by: MatchBy| {
        let comment = listed.comment;
        let text = match (by, comment.field("date")) {
            (MatchBy::DateOrId, Some(_)) => Text::default(),
            (MatchBy::DateOrId, None) => listed.id.clone(),
            _ => stringify(&comment.text),
        };
        let place = matches!(by, MatchBy::Place).then(|| listed.places());
        let next_text = matches!(by, MatchBy::NextText).then(|| listed.next_text());
        (comment.attributes.clone(), text, place, next_text)
    };
    let mut places = vec![None; old.len()];
    let mut used = HashSet::new();
    for by in [
        MatchBy::Place,
        MatchBy::NextText,
        MatchBy::Text,
        MatchBy::DateOrId,
    ] {
        let mut free = HashMap::<_, VecDeque<_>>::new();
        for (at, comment) in new.iter().enumerate() {
            if !used.contains(&at) {
                free.entry(key(comment, by)).or_default().push_back(at);
            }
        }
        for (place, comment) in places.iter_mut().zip(old) {
            if place.is_none() {
                *place = free
                    .get_mut(&key(comment, by))
                    .and_then(VecDeque::pop_front);
                used.extend(*place);
            }
        }
    }
    places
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
    new: &[Listed<'_>],
    known: &[Listed<'_>],
    ids: &mut FreeIds,
    is_same: fn(&Listed<'_>, &Listed<'_>) -> bool,
) -> NewIds {
    let places = pairs(new, known).into_iter();
    let new_ids = places.zip(new).map(|(place, new)| {
        let same = place.and_then(|at| known.get(at));
        let same = same.filter(|known| known.comment == new.comment && is_same(known, new));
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
        .map_or_else(Vec::new, |base| listed(&base.doc, &base.comments));
    let mut our_list = listed(&ours.doc, &ours.comments);
    let mut their_list = listed(&theirs.doc, &theirs.comments);
    let places = pairs(&old, &our_list)
        .into_iter()
        .zip(pairs(&old, &their_list));
    let (mut base_ids, mut their_ids) = (NewIds::new(), NewIds::new());
    let mut both_changed = false;
    for (old, (our, their)) in old.iter().zip(places) {
        let mut our = our.and_then(|at| our_list.get(at));
        let mut their = their.and_then(|at| their_list.get(at));
        let [old_text, our_text, their_text] =
            [Some(old), our, their].map(|side| side.map(|side| &side.comment.text));
        if our_text != old_text && their_text != old_text && our_text != their_text {
            both_changed |= our.is_some() && their.is_some();
            (our, their) = (None, None);
        }
        let is_sure =
            |side: &Listed<'_>| side.equal_count == old.equal_count || side.is_same_comment(old);
        if our.is_some_and(|our| !is_sure(our)) && their.is_some_and(|their| !is_sure(their)) {
            (our, their) = (None, None);
        }
        let name = our.map_or_else(|| ids.take(), |our| our.id.clone());
        if let Some(their) = their {
            their_ids.insert(their.id.clone(), name.clone());
        }
        base_ids.insert(old.id.clone(), name);
    }
    let known: HashSet<_> = base_ids.values().collect();
    our_list.retain(|our| !known.contains(&our.id));
    their_list.retain(|their| !their_ids.contains_key(&their.id));
    their_ids.extend(new_ids(&their_list, &our_list, &mut ids, |our, their| {
        our.is_same_comment(their)
    }));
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
    let text = if theirs == base || theirs == ours {
        &*ours
    } else if ours == base {
        &*theirs
    } else {
        let markers = our_markers.into_iter().chain(their_markers);
        let is_start =
            |inline: &Inline| marker(inline).is_some_and(|(kind, _)| kind == Marker::Start);
        let (starts, ends) = markers
            .map(|(_, inline)| inline)
            .partition(|inline| is_start(inline));
        return Settled::Conflict { starts, ends };
    };
    let mut markers = vec![Vec::new(); text.len() + 1];
    for (side, old) in [(our_markers, &*ours), (their_markers, &*theirs)] {
        for (at, inline) in side {
            if let Some(place) = markers.get_mut(new_place(at, &inline, old, text)) {
                place.push(inline);
            }
        }
    }
    let mut settled = Vec::new();
    for (at, markers) in markers.into_iter().enumerate() {
        settled.extend(markers);
        settled.extend(text.get(at).cloned());
    }
    Settled::Text(settled)
}

fn take_markers(inlines: &mut Vec<Inline>) -> Vec<(usize, Inline)> {
    struct Nested(Vec<Inline>);
    impl VisitorMut for Nested {
        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            let markers = inlines.extract_if(.., |inline| marker(inline).is_some());
            self.0.extend(markers);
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
        inlines.push(inline);
    }
    markers
}

fn new_place(at: usize, inline: &Inline, old: &[Inline], new: &[Inline]) -> usize {
    let same = |pairs: &mut dyn Iterator<Item = (&Inline, &Inline)>| {
        pairs.take_while(|(old, new)| old == new).count()
    };
    let start = same(&mut old.iter().zip(new));
    let rest = old.len().min(new.len()) - start;
    let end = same(&mut old.iter().rev().zip(new.iter().rev())).min(rest);
    if at <= start {
        at
    } else if at + end >= old.len() {
        new.len() + at - old.len()
    } else if matches!(marker(inline), Some((Marker::Start, _))) {
        start
    } else {
        new.len() - end
    }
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
        [listed(doc, comments), listed(&file.doc, &file.comments)].map(|mut list| {
            list.retain(|listed| !ours.contains(&listed.id));
            list
        });
    let new_ids = new_ids(&new, &known, &mut ids, |_, _| true);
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
    let [merged, file] = [listed(doc, comments), listed(&file.doc, &file.comments)];
    let mut places = pairs(&merged, &file).into_iter().zip(&merged);
    merged.len() == file.len()
        && places.all(|(place, merged)| {
            let found = place.and_then(|at| file.get(at));
            found.is_some_and(|found| found.comment == merged.comment)
        })
}
