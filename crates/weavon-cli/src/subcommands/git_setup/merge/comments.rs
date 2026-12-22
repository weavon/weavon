//! The comments of a merge. The document of a side has only a marker at the
//! start and at the end of each comment. The texts are apart from it, so that
//! a comment does not change the text that the merge compares.

use std::collections::{HashMap, HashSet, VecDeque};

use weavon::ast::walk::{VisitorMut, Walkable, query_inlines, walk_inlines_mut, walk_mut};
use weavon::ast::{Inline, Pandoc, Text};
use weavon::shared::stringify;

use super::source::Side;

const START: &str = "comment-start";
const END: &str = "comment-end";
const ID: &str = "comment-id";

#[derive(Clone, PartialEq)]
pub(super) struct Comment {
    /// The author and the date.
    by: Vec<(Text, Text)>,
    pub(super) text: Vec<Inline>,
}

impl Comment {
    pub(super) fn field(&self, name: &str) -> Option<&str> {
        let field = self.by.iter().find(|(key, _)| key == name)?;
        Some(&field.1)
    }
}

/// The comments of a document by their identifier.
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

/// Moves the author, the date and the text of each comment out of `doc`.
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
                let mut by = std::mem::take(&mut span.0.attributes);
                by.retain(|(key, _)| key != ID);
                set_id(&mut inline, id.clone());
                inlines.push(inline);
                match kind {
                    Marker::Start => {
                        self.0.entry(id).or_insert(Comment { by, text });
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

/// Moves each comment to its marker again.
pub(super) fn put(doc: &mut Pandoc, comments: &Comments) {
    walk_inlines_mut(doc, |inline| {
        if let Some((Marker::Start, id)) = marker(inline)
            && let Some(comment) = comments.get(&id)
            && let Inline::Span(span) = inline
        {
            span.0.attributes.extend(comment.by.iter().cloned());
            span.1.clone_from(&comment.text);
        }
    });
}

pub(super) type Listed<'a> = (Text, &'a Comment);

pub(super) fn listed<'a>(doc: &Pandoc, comments: &'a Comments) -> Vec<Listed<'a>> {
    let mut list = Vec::new();
    query_inlines(doc, |inline| {
        if let Some((Marker::Start, id)) = marker(inline)
            && let Some(comment) = comments.get(&id)
        {
            list.push((id, comment));
        }
    });
    list
}

/// Returns for each comment of `old` the place of the same comment in `new`.
/// Without an equal comment, that is one of the same author with the same
/// date, or with the same identifier when it has no date.
fn pairs(old: &[Listed<'_>], new: &[Listed<'_>]) -> Vec<Option<usize>> {
    let key = |(id, comment): &Listed<'_>, equal: bool| {
        let part = match comment.field("date") {
            _ if equal => stringify(&comment.text),
            Some(_) => Text::default(),
            None => id.clone(),
        };
        (comment.by.clone(), part)
    };
    let mut places = vec![None; old.len()];
    let mut used = HashSet::new();
    for equal in [true, false] {
        let mut free = HashMap::<_, VecDeque<_>>::new();
        for (at, comment) in new.iter().enumerate() {
            if !used.contains(&at) {
                free.entry(key(comment, equal)).or_default().push_back(at);
            }
        }
        for (place, comment) in places.iter_mut().zip(old) {
            if place.is_none() {
                *place = free
                    .get_mut(&key(comment, equal))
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

/// The new identifier of each comment of a file.
type Names = HashMap<Text, Text>;

/// Gives each comment of `new` the identifier of the equal comment of `known`,
/// or a free one.
fn names(new: &[Listed<'_>], known: &[Listed<'_>], ids: &mut FreeIds) -> Names {
    let places = pairs(new, known).into_iter();
    let names = places.zip(new).map(|(place, (id, comment))| {
        let same = place.and_then(|at| known.get(at));
        let same = same.filter(|(_, known)| known == comment);
        let name = same.map_or_else(|| ids.take(), |(id, _)| id.clone());
        (id.clone(), name)
    });
    names.collect()
}

fn rename(doc: &mut Pandoc, comments: &mut Comments, names: &Names) {
    walk_inlines_mut(doc, |inline| {
        if let Some((_, id)) = marker(inline)
            && let Some(name) = names.get(&id)
        {
            set_id(inline, name.clone());
        }
    });
    let old = std::mem::take(comments).into_iter();
    comments.extend(old.map(|(id, comment)| (names.get(&id).cloned().unwrap_or(id), comment)));
}

/// Gives each comment one identifier in all three files, the identifier of
/// ours. Word numbers the comments again when it saves a file, so a number
/// names different comments in two files. Returns `true` when both sides
/// changed one comment. The two texts are then two comments.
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
    let (mut base_names, mut their_names) = (Names::new(), Names::new());
    let mut both_changed = false;
    for ((id, comment), (our, their)) in old.iter().zip(places) {
        let mut our = our.and_then(|at| our_list.get(at));
        let mut their = their.and_then(|at| their_list.get(at));
        let text = |side: Option<&Listed<'_>>| side.map(|(_, comment)| comment.text.clone());
        let old = Some(&comment.text);
        // A changed text stays when the other side deletes the comment.
        if text(our).as_ref() != old && text(their).as_ref() != old && text(our) != text(their) {
            both_changed |= our.is_some() && their.is_some();
            (our, their) = (None, None);
        }
        let name = our.map_or_else(|| ids.take(), |(id, _)| id.clone());
        if let Some((id, _)) = their {
            their_names.insert(id.clone(), name.clone());
        }
        base_names.insert(id.clone(), name);
    }
    let known: HashSet<_> = base_names.values().collect();
    our_list.retain(|(id, _)| !known.contains(id));
    their_list.retain(|(id, _)| !their_names.contains_key(id));
    their_names.extend(names(&their_list, &our_list, &mut ids));
    if let Some(base) = base {
        rename(&mut base.doc, &mut base.comments, &base_names);
    }
    theirs.change(|doc, comments| rename(doc, comments, &their_names));
    both_changed
}

/// Returns the comments of the merge. After [`align`], at most one side
/// changed each comment.
pub(super) fn merge(base: &Comments, ours: &Comments, theirs: &Comments) -> Comments {
    let mut merged = ours.clone();
    for (id, comment) in theirs {
        if ours.get(id).is_none_or(|ours| base.get(id) == Some(ours)) {
            merged.insert(id.clone(), comment.clone());
        }
    }
    merged
}

/// A conflict without its markers.
pub(super) enum Settled {
    /// Only one side changed the text.
    Text(Vec<Inline>),
    /// The markers before and after the texts of both sides.
    Conflict([Vec<Inline>; 2]),
}

/// Takes the markers out of the texts of a conflict, because a comment is not
/// a change of the text.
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
        return Settled::Conflict([starts, ends]);
    };
    let mut markers = Vec::new();
    for (side, old) in [(our_markers, &*ours), (their_markers, &*theirs)] {
        markers.extend(
            side.into_iter()
                .map(|(at, inline)| (new_place(at, &inline, old, text), inline)),
        );
    }
    markers.sort_by_key(|(at, _)| *at);
    let mut markers = markers.into_iter().peekable();
    let mut settled = Vec::new();
    for (at, inline) in text.iter().enumerate() {
        while let Some((_, marker)) = markers.next_if(|(place, _)| *place <= at) {
            settled.push(marker);
        }
        settled.push(inline.clone());
    }
    settled.extend(markers.map(|(_, marker)| marker));
    Settled::Text(settled)
}

/// Returns each marker with its place in the text that stays.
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

/// Returns the place in `new` for a marker at the place `at` of `old`. A
/// comment on a part that changed is then on the new part.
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

/// Makes one comment for each marker. A conflict shows a paragraph of ours and
/// of theirs, and both can have the same comment. A comment that one side
/// deletes has no marker.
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
    let list = listed(doc, comments).into_iter();
    let used: HashSet<_> = list.map(|(id, _)| id).collect();
    comments.retain(|id, _| used.contains(id));
}

/// Gives each comment that `file` got after `ours` the identifier that it has
/// in `file`.
pub(super) fn follow(doc: &mut Pandoc, comments: &mut Comments, ours: &HashSet<Text>, file: &Side) {
    let mut ids = FreeIds::new(&[comments, &file.comments]);
    let [new, known] =
        [listed(doc, comments), listed(&file.doc, &file.comments)].map(|mut list| {
            list.retain(|(id, _)| !ours.contains(id));
            list
        });
    let names = names(&new, &known, &mut ids);
    rename(doc, comments, &names);
}

/// Returns `true` when a comment of `node` has another text in `file`.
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

/// Returns the text in `file` and the text in the merge of each comment with a
/// new text.
pub(super) fn changed_texts<'a>(
    doc: &Pandoc,
    comments: &'a Comments,
    file: &'a Comments,
) -> Vec<(&'a [Inline], &'a [Inline])> {
    let list = listed(doc, comments).into_iter();
    let texts = list.filter_map(|(id, new)| Some((&*file.get(&id)?.text, &*new.text)));
    texts.filter(|(old, new)| old != new).collect()
}

/// Returns `true` when `file` has the comments of the merge and no other.
pub(super) fn are_in(doc: &Pandoc, comments: &Comments, file: &Side) -> bool {
    let [merged, file] = [listed(doc, comments), listed(&file.doc, &file.comments)];
    let mut places = pairs(&merged, &file).into_iter().zip(&merged);
    merged.len() == file.len()
        && places.all(|(place, (_, comment))| {
            let found = place.and_then(|at| file.get(at));
            found.is_some_and(|(_, found)| found == comment)
        })
}
