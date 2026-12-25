//! The merge of two edited copies of one document.
//!
//! [`merge`] takes the base document and two edited copies, `ours` and
//! `theirs`. A part that only one side changed gets that change. A part that
//! both sides changed in the same way gets the change one time. Changes in
//! different words of one paragraph, in different cells of one table and in
//! different items of one list all merge.
//!
//! # Moves
//!
//! When one side moves a block, a list item, a table row or a table column
//! and the other side edits it, the edit goes to the new place.
//!
//! # Conflicts
//!
//! Two changes conflict when the sides change the same words, when one side
//! edits or moves a part that the other side deletes, when both sides insert
//! different parts at one place, and when both sides move a part to
//! different places. Changes with fewer than two words between them also
//! conflict, because `45 days` and `30 weeks` do not make `45 weeks`.
//!
//! The merged document has a marker at the place of each conflict. The
//! marker keeps the content of both sides.
//!
//! * In blocks, the marker is a `Div` with the class `conflict`. Its
//!   children are three `Div` elements with the classes `ours`, `base` and
//!   `theirs`.
//! * In text, the marker is a `Span` with the same class and three `Span`
//!   children.
//! * In a table, the rows of both sides follow each other. Each row has the
//!   class `conflict` and the class `ours` or `theirs`.
//! * In the metadata, a value that is not text becomes a map with the keys
//!   `conflict-ours`, `conflict-base` and `conflict-theirs`.
//!
//! The attribute `conflict` of a `Div`, a `Span` or a row, and the key
//! `conflict` of a map, hold the [`Conflict::number`]. A side that has no
//! value has no key in the map.
//!
//! ```
//! use weavon_align::merge3::{MergeOptions, merge};
//! use weavon_ast::{Block, Inline, Pandoc};
//!
//! let doc = |lines: &[&str]| Pandoc {
//!     meta: Default::default(),
//!     blocks: lines
//!         .iter()
//!         .map(|line| Block::Para(vec![Inline::Str((*line).into())]))
//!         .collect(),
//! };
//! let base = doc(&["alpha", "beta"]);
//! let ours = doc(&["first", "alpha", "beta"]);
//! let theirs = doc(&["alpha", "beta", "last"]);
//! let merged = merge(&base, &ours, &theirs, &MergeOptions::default(), &mut || true)?;
//! assert!(merged.is_clean());
//! assert_eq!(merged.document, doc(&["first", "alpha", "beta", "last"]));
//! # Ok::<(), weavon_align::CompareError>(())
//! ```

mod inline;
mod order;
mod places;
mod table;

use std::collections::BTreeMap;

use weavon_ast::align::{Budget, NoteBodies, key};
use weavon_ast::json::JsonWriter;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Caption, Inline, Meta, MetaValue, Pandoc, SortCold as _, Text};
use weavon_core::shared::stringify;

use self::order::{Links, Slot, Triple, merge_order};
use crate::address::Address;
use crate::compare::{CompareError, CompareLimits, cap, checked_nodes, not_cancelled, text_of};
use crate::similar::{Bag, Rarity};

const PAIR_PERCENT: u32 = 40;
const MOVE_WORDS: usize = 3;

/// Why two changes cannot merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictKind {
    /// Both sides changed the same part in different ways.
    EditEdit,
    /// One side edited a part that the other side deleted.
    EditDelete,
    /// Both sides inserted different parts at one place.
    InsertInsert,
    /// One side inserted a part between parts that the other side deleted.
    InsertDelete,
    /// Both sides moved a part, to different places.
    MoveMove,
    /// One side moved a part that the other side deleted.
    MoveDelete,
}

impl ConflictKind {
    /// The name in the JSON output and in the markers.
    pub fn name(self) -> &'static str {
        match self {
            Self::EditEdit => "edit_edit",
            Self::EditDelete => "edit_delete",
            Self::InsertInsert => "insert_insert",
            Self::InsertDelete => "insert_delete",
            Self::MoveMove => "move_move",
            Self::MoveDelete => "move_delete",
        }
    }
}

/// Two changes that cannot merge.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The value of the attribute `conflict` of the marker.
    pub number: u32,
    /// Why the changes cannot merge.
    pub kind: ConflictKind,
    /// The place of the marker in the merged document.
    pub address: Option<Address>,
    /// The text of the base.
    pub base: String,
    /// The text of ours. It is empty for a part that ours deleted.
    pub ours: String,
    /// The text of theirs. It is empty for a part that theirs deleted.
    pub theirs: String,
}

impl Conflict {
    fn write(&self, w: &mut JsonWriter) {
        let address = self.address.as_ref().map(Address::to_string);
        w.object(|w| {
            w.field_u64("number", self.number.into());
            w.field_str("kind", self.kind.name());
            w.field_opt_str("address", address.as_deref());
            w.field_str("base", &self.base);
            w.field_str("ours", &self.ours);
            w.field_str("theirs", &self.theirs);
        });
    }
}

/// The settings of [`merge`].
#[derive(Debug, Clone, Copy, Default)]
pub struct MergeOptions {
    /// The caps of the comparison.
    pub limits: CompareLimits,
}

/// The result of [`merge`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Merge {
    /// The merged document, with a marker for each conflict.
    pub document: Pandoc,
    /// The conflicts, in the order of their numbers.
    pub conflicts: Vec<Conflict>,
    /// `false` when the step cap ended the search for pairs. The merged
    /// document is still correct, but it can have more conflicts.
    pub complete: bool,
}

impl Merge {
    /// `true` when all changes merged.
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }

    /// The conflicts as JSON, with the schema `weavon-merge/1`.
    pub fn to_json(&self, indent: Option<usize>) -> String {
        let mut writer = indent.map_or_else(JsonWriter::new, JsonWriter::pretty);
        writer.object(|w| {
            w.field_str("schema", "weavon-merge/1");
            w.field_bool("clean", self.is_clean());
            w.field_bool("complete", self.complete);
            w.field("conflicts", |w| {
                w.array(|w| {
                    for conflict in &self.conflicts {
                        w.item(|w| conflict.write(w));
                    }
                });
            });
        });
        writer.into_string()
    }
}

/// Merges the changes from `base` to `ours` and from `base` to `theirs`.
/// `check` runs at regular intervals, and the work stops when it returns
/// `false`.
///
/// # Errors
///
/// A document is above a cap of [`CompareLimits`], or `check` stopped the
/// work.
pub fn merge(
    base: &Pandoc,
    ours: &Pandoc,
    theirs: &Pandoc,
    options: &MergeOptions,
    check: &mut dyn FnMut() -> bool,
) -> Result<Merge, CompareError> {
    let mut first = 1;
    for doc in [base, ours, theirs] {
        let nodes = checked_nodes(doc, &options.limits)?;
        let bytes = nodes
            .iter()
            .filter_map(weavon_scene::tokens::node_tokens)
            .try_fold(0usize, |sum, tokens| {
                let sum = sum + tokens.text().len();
                cap("bytes of text", sum, options.limits.max_text_bytes).map(|()| sum)
            });
        bytes?;
        first = first.max(places::last_number(&nodes).saturating_add(1));
    }
    let mut budget = Budget::new(options.limits.max_steps, check);
    not_cancelled(&mut budget)?;
    let mut merger = Merger {
        budget: &mut budget,
        first,
        conflicts: Vec::new(),
    };
    let meta = merger.meta(&base.meta.0, &ours.meta.0, &theirs.meta.0);
    let blocks = merger.blocks(&base.blocks, &ours.blocks, &theirs.blocks);
    let mut conflicts = merger.conflicts;
    not_cancelled(&mut budget)?;
    let document = Pandoc {
        meta: Meta(meta),
        blocks,
    };
    if !conflicts.is_empty() {
        places::set_addresses(&mut conflicts, &document);
    }
    Ok(Merge {
        document,
        conflicts,
        complete: !budget.is_empty(),
    })
}

#[derive(Debug, Clone, Copy)]
struct Three<T> {
    base: T,
    ours: T,
    theirs: T,
}

impl<T> Three<T> {
    fn map<U>(self, mut f: impl FnMut(T) -> U) -> Three<U> {
        Three {
            base: f(self.base),
            ours: f(self.ours),
            theirs: f(self.theirs),
        }
    }

    fn of(&self, side: Side) -> &T {
        match side {
            Side::Base => &self.base,
            Side::Ours => &self.ours,
            Side::Theirs => &self.theirs,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Side {
    Base,
    Ours,
    Theirs,
}

const SIDES: Three<Side> = Three {
    base: Side::Base,
    ours: Side::Ours,
    theirs: Side::Theirs,
};

fn pick_side(equal: &dyn Fn(Side, Side) -> bool) -> Option<Side> {
    if equal(Side::Ours, Side::Theirs) || equal(Side::Theirs, Side::Base) {
        Some(Side::Ours)
    } else {
        equal(Side::Ours, Side::Base).then_some(Side::Theirs)
    }
}

fn pick<T: PartialEq>(base: T, ours: T, theirs: T) -> Option<T> {
    if ours == theirs || theirs == base {
        Some(ours)
    } else if ours == base {
        Some(theirs)
    } else {
        None
    }
}

const SMALL_ATTR_TOTAL: usize = 32;

fn attr_index(attrs: &[(Text, Text)]) -> Vec<(&str, usize)> {
    let mut index: Vec<(&str, usize)> = attrs
        .iter()
        .enumerate()
        .map(|(at, (name, _))| (name.as_str(), at))
        .collect();
    index.sort_cold();
    index.dedup_by(|later, first| later.0 == first.0);
    index
}

fn attr_lookup<'a>(
    index: &[(&str, usize)],
    attrs: &'a [(Text, Text)],
    name: &str,
) -> Option<&'a str> {
    let at = index.binary_search_by_key(&name, |&(key, _)| key).ok()?;
    Some(attrs.at(index.at(at).1).1.as_str())
}

fn merge_attr(base: &Attr, ours: &Attr, theirs: &Attr) -> Option<Attr> {
    if let Some(attr) = pick(base, ours, theirs) {
        return Some(attr.clone());
    }
    let id = pick(&base.id, &ours.id, &theirs.id)?.clone();
    let mut classes = ours.classes.clone();
    classes.retain(|class| theirs.classes.contains(class) || !base.classes.contains(class));
    for class in &theirs.classes {
        if !base.classes.contains(class) && !classes.contains(class) {
            classes.push(class.clone());
        }
    }
    let mut attributes = Vec::new();
    let total = base.attributes.len() + ours.attributes.len() + theirs.attributes.len();
    if total <= SMALL_ATTR_TOTAL {
        let mut names: Vec<&Text> = Vec::new();
        for (name, _) in ours.attributes.iter().chain(&theirs.attributes) {
            if names.contains(&name) {
                continue;
            }
            names.push(name);
            if let Some(value) = pick(base.get(name), ours.get(name), theirs.get(name))? {
                attributes.push((name.clone(), value.into()));
            }
        }
    } else {
        let base_index = attr_index(&base.attributes);
        let ours_index = attr_index(&ours.attributes);
        let theirs_index = attr_index(&theirs.attributes);
        for (at, (name, value)) in ours.attributes.iter().enumerate() {
            let Ok(slot) = ours_index.binary_search_by_key(&name.as_str(), |&(k, _)| k) else {
                continue;
            };
            if ours_index.at(slot).1 != at {
                continue;
            }
            let base_value = attr_lookup(&base_index, &base.attributes, name);
            let theirs_value = attr_lookup(&theirs_index, &theirs.attributes, name);
            if let Some(value) = pick(base_value, Some(value.as_str()), theirs_value)? {
                attributes.push((name.clone(), value.into()));
            }
        }
        for (at, (name, value)) in theirs.attributes.iter().enumerate() {
            if ours_index
                .binary_search_by_key(&name.as_str(), |&(k, _)| k)
                .is_ok()
            {
                continue;
            }
            let Ok(slot) = theirs_index.binary_search_by_key(&name.as_str(), |&(k, _)| k) else {
                continue;
            };
            if theirs_index.at(slot).1 != at {
                continue;
            }
            let base_value = attr_lookup(&base_index, &base.attributes, name);
            if let Some(value) = pick(base_value, None, Some(value.as_str()))? {
                attributes.push((name.clone(), value.into()));
            }
        }
    }
    Some(Attr {
        id,
        classes,
        attributes,
    })
}

trait Part: Clone + PartialEq {
    /// Only items with equal kinds can pair.
    fn kind(&self) -> u8 {
        0
    }
    fn hash(&self) -> u64;
    fn text(&self) -> String;
    fn merge(merger: &mut Merger<'_, '_>, parts: Three<&Self>) -> Option<Self>;
    fn conflict(number: u32, kind: ConflictKind, parts: Three<Vec<Self>>) -> Self;
}

trait Lists {
    fn len(&self, side: Side) -> usize;
    fn kind(&self, side: Side, at: usize) -> u8;
    fn hash(&self, side: Side, at: usize) -> u64;
    fn text(&self, side: Side, at: usize) -> String;
    fn equal(&self, a: (Side, usize), b: (Side, usize)) -> bool;
    fn copy(&mut self, side: Side, at: usize);
    fn merge(&mut self, merger: &mut Merger<'_, '_>, at: Three<usize>) -> bool;
    fn conflict(&mut self, number: u32, kind: ConflictKind, at: Three<&[u32]>);
}

struct Parts<'p, P> {
    sides: Three<&'p [P]>,
    out: Vec<P>,
}

impl<'p, P> Parts<'p, P> {
    fn new(sides: Three<&'p [P]>) -> Self {
        Self {
            sides,
            out: Vec::new(),
        }
    }

    fn item(&self, side: Side, at: usize) -> &'p P {
        self.sides.of(side).at(at)
    }
}

impl<P: Part> Lists for Parts<'_, P> {
    fn len(&self, side: Side) -> usize {
        self.sides.of(side).len()
    }

    fn kind(&self, side: Side, at: usize) -> u8 {
        self.item(side, at).kind()
    }

    fn hash(&self, side: Side, at: usize) -> u64 {
        self.item(side, at).hash()
    }

    fn text(&self, side: Side, at: usize) -> String {
        self.item(side, at).text()
    }

    fn equal(&self, a: (Side, usize), b: (Side, usize)) -> bool {
        self.item(a.0, a.1) == self.item(b.0, b.1)
    }

    fn copy(&mut self, side: Side, at: usize) {
        self.out.push(self.item(side, at).clone());
    }

    fn merge(&mut self, merger: &mut Merger<'_, '_>, at: Three<usize>) -> bool {
        let merged = P::merge(merger, SIDES.map(|side| self.item(side, *at.of(side))));
        let is_merged = merged.is_some();
        self.out.extend(merged);
        is_merged
    }

    fn conflict(&mut self, number: u32, kind: ConflictKind, at: Three<&[u32]>) {
        let items = SIDES.map(|side| {
            let items = at.of(side).iter();
            items
                .map(|&at| self.item(side, at as usize).clone())
                .collect()
        });
        self.out.push(P::conflict(number, kind, items));
    }
}

impl Part for Block {
    fn kind(&self) -> u8 {
        match self {
            Block::Plain(_) | Block::Para(_) | Block::Header(_) => 0,
            Block::LineBlock(_) => 1,
            Block::CodeBlock(_) => 2,
            Block::RawBlock(_) => 3,
            Block::BlockQuote(_) => 4,
            Block::OrderedList(_) | Block::BulletList(_) => 5,
            Block::DefinitionList(_) => 6,
            Block::HorizontalRule => 7,
            Block::Table(_) => 8,
            Block::Figure(_) => 9,
            Block::Div(_) => 10,
        }
    }

    fn hash(&self) -> u64 {
        key(self, NoteBodies::Hash)
    }

    fn text(&self) -> String {
        text_of(std::slice::from_ref(self))
    }

    fn merge(merger: &mut Merger<'_, '_>, parts: Three<&Self>) -> Option<Self> {
        merger.block(parts)
    }

    fn conflict(number: u32, kind: ConflictKind, parts: Three<Vec<Self>>) -> Self {
        block_marker(number, kind, parts)
    }
}

impl Part for Vec<Block> {
    fn hash(&self) -> u64 {
        key(self, NoteBodies::Hash)
    }

    fn text(&self) -> String {
        text_of(self)
    }

    fn merge(merger: &mut Merger<'_, '_>, parts: Three<&Self>) -> Option<Self> {
        Some(merger.sequence(parts.map(Vec::as_slice)))
    }

    fn conflict(number: u32, kind: ConflictKind, parts: Three<Vec<Self>>) -> Self {
        let list = |mut items: Vec<Self>| match items.len() {
            0 | 1 => items.pop().unwrap_or_default(),
            _ => vec![Block::BulletList(items)],
        };
        vec![block_marker(number, kind, parts.map(list))]
    }
}

type Definition = (Vec<Inline>, Vec<Vec<Block>>);

impl Part for Definition {
    fn hash(&self) -> u64 {
        let term = key(&self.0, NoteBodies::Hash);
        crate::compare::mix(term) ^ key(&self.1, NoteBodies::Hash)
    }

    fn text(&self) -> String {
        text_of(&[Block::DefinitionList(vec![self.clone()])])
    }

    fn merge(merger: &mut Merger<'_, '_>, parts: Three<&Self>) -> Option<Self> {
        let term = merger.inlines(parts.map(|item| item.0.as_slice()));
        let definitions = merger.sequence(parts.map(|item| item.1.as_slice()));
        Some((term, definitions))
    }

    fn conflict(number: u32, kind: ConflictKind, parts: Three<Vec<Self>>) -> Self {
        let list = |items: Vec<Self>| match items.len() {
            0 => Vec::new(),
            _ => vec![Block::DefinitionList(items)],
        };
        let marker = block_marker(number, kind, parts.map(list));
        (Vec::new(), vec![vec![marker]])
    }
}

impl Part for Vec<Inline> {
    fn hash(&self) -> u64 {
        key(self, NoteBodies::Hash)
    }

    fn text(&self) -> String {
        inline::text(self)
    }

    fn merge(merger: &mut Merger<'_, '_>, parts: Three<&Self>) -> Option<Self> {
        Some(merger.inlines(parts.map(Vec::as_slice)))
    }

    fn conflict(number: u32, kind: ConflictKind, parts: Three<Vec<Self>>) -> Self {
        let lines = |lines: Vec<Self>| lines.join(&Inline::LineBreak);
        vec![inline_marker(number, kind, parts.map(lines))]
    }
}

/// A line of a code block. A conflict has no marker in code, so the caller
/// makes one conflict of the whole block.
#[derive(Clone, PartialEq)]
struct Line<'t>(&'t str);

impl Part for Line<'_> {
    fn hash(&self) -> u64 {
        crate::compare::stable_hash(self.0.as_bytes())
    }

    fn text(&self) -> String {
        self.0.to_owned()
    }

    fn merge(_: &mut Merger<'_, '_>, _: Three<&Self>) -> Option<Self> {
        None
    }

    fn conflict(_: u32, _: ConflictKind, _: Three<Vec<Self>>) -> Self {
        Line("")
    }
}

fn marker_attr(number: u32, kind: ConflictKind, side: Option<&str>) -> Attr {
    let mut classes: Vec<Text> = vec![places::CLASS.into()];
    classes.extend(side.map(Text::from));
    let attributes = vec![
        (places::NUMBER.into(), number.to_string().into()),
        ("kind".into(), kind.name().into()),
    ];
    Attr::new("", classes, attributes)
}

fn side_attr(side: &str) -> Attr {
    Attr::new("", vec![side.into()], Vec::new())
}

fn block_marker(number: u32, kind: ConflictKind, parts: Three<Vec<Block>>) -> Block {
    let side = |name, blocks| Block::div(side_attr(name), blocks);
    Block::div(
        marker_attr(number, kind, None),
        vec![
            side("ours", parts.ours),
            side("base", parts.base),
            side("theirs", parts.theirs),
        ],
    )
}

fn inline_marker(number: u32, kind: ConflictKind, parts: Three<Vec<Inline>>) -> Inline {
    let side = |name, inlines| Inline::span(side_attr(name), inlines);
    Inline::span(
        marker_attr(number, kind, None),
        vec![
            side("ours", parts.ours),
            side("base", parts.base),
            side("theirs", parts.theirs),
        ],
    )
}

struct Merger<'b, 'c> {
    budget: &'b mut Budget<'c>,
    first: u32,
    conflicts: Vec<Conflict>,
}

impl Merger<'_, '_> {
    fn record(&mut self, kind: ConflictKind, texts: Three<String>) -> u32 {
        let number = self.first.saturating_add(self.conflicts.len() as u32);
        self.conflicts.push(Conflict {
            number,
            kind,
            address: None,
            base: texts.base,
            ours: texts.ours,
            theirs: texts.theirs,
        });
        number
    }

    fn part(&mut self, lists: &mut dyn Lists, at: Three<usize>) {
        let equal = |a: Side, b: Side| lists.equal((a, *at.of(a)), (b, *at.of(b)));
        if let Some(side) = pick_side(&equal) {
            return lists.copy(side, *at.of(side));
        }
        let before = self.conflicts.len();
        if lists.merge(self, at) {
            return;
        }
        self.conflicts.truncate(before);
        let at = at.map(|at| [at as u32]);
        let at = SIDES.map(|side| at.of(side).as_slice());
        self.part_conflict(lists, ConflictKind::EditEdit, at);
    }

    fn part_conflict(&mut self, lists: &mut dyn Lists, kind: ConflictKind, at: Three<&[u32]>) {
        let texts = SIDES.map(|side| {
            let items = at.of(side).iter();
            let texts: Vec<String> = items.map(|&at| lists.text(side, at as usize)).collect();
            texts.join("\n")
        });
        let number = self.record(kind, texts);
        lists.conflict(number, kind, at);
    }

    fn sequence<P: Part>(&mut self, sides: Three<&[P]>) -> Vec<P> {
        let mut parts = Parts::new(sides);
        self.lists(&mut parts);
        parts.out
    }

    fn lists(&mut self, lists: &mut dyn Lists) {
        let equal = |a: Side, b: Side| {
            let len = lists.len(a);
            len == lists.len(b) && (0..len).all(|at| lists.equal((a, at), (b, at)))
        };
        if let Some(side) = pick_side(&equal) {
            for at in 0..lists.len(side) {
                lists.copy(side, at);
            }
            return;
        }
        for slot in self.order(lists) {
            match slot {
                Slot::One(Triple { base, ours, theirs }) => match (base, ours, theirs) {
                    (Some(base), Some(ours), Some(theirs)) => {
                        let at = Three { base, ours, theirs }.map(|at| at as usize);
                        self.part(lists, at);
                    }
                    (_, Some(ours), _) => lists.copy(Side::Ours, ours as usize),
                    (_, None, Some(theirs)) => lists.copy(Side::Theirs, theirs as usize),
                    (_, None, None) => {}
                },
                Slot::Clash(clash) => {
                    let at = Three {
                        base: clash.base.as_slice(),
                        ours: &clash.ours,
                        theirs: &clash.theirs,
                    };
                    self.part_conflict(lists, clash.kind, at);
                }
            }
        }
    }

    fn order(&mut self, lists: &dyn Lists) -> Vec<Slot> {
        let budget = &mut *self.budget;
        let read = SIDES.map(|side| -> (Vec<u64>, Vec<Bag>) {
            (0..lists.len(side))
                .map(|at| {
                    let bag = Bag::of_text(&lists.text(side, at), budget);
                    (lists.hash(side, at), bag)
                })
                .unzip()
        });
        let (base_keys, base_bags) = &read.base;
        let mut links = |side: Side| {
            let (keys, bags) = read.of(side);
            let rarity = Rarity::new(base_bags.iter().chain(bags));
            let mut percent = |i: usize, j: usize, budget: &mut Budget<'_>| {
                if lists.kind(Side::Base, i) != lists.kind(side, j) {
                    return 0;
                }
                rarity.percent(base_bags.at(i), bags.at(j), budget)
            };
            let movable = |i: usize| base_bags.at(i).tokens().len() >= MOVE_WORDS;
            let mut links = Links::new(
                base_keys,
                keys,
                PAIR_PERCENT,
                &mut percent,
                &movable,
                budget,
            );
            links.mark_equal(&mut |i, j| lists.equal((Side::Base, i as usize), (side, j as usize)));
            links
        };
        let (ours, theirs) = (links(Side::Ours), links(Side::Theirs));
        merge_order(&ours, &theirs, &mut |i, j| {
            lists.equal((Side::Ours, i as usize), (Side::Theirs, j as usize))
        })
    }

    fn blocks(&mut self, base: &[Block], ours: &[Block], theirs: &[Block]) -> Vec<Block> {
        self.sequence(Three { base, ours, theirs })
    }

    fn block(&mut self, parts: Three<&Block>) -> Option<Block> {
        let Three { base, ours, theirs } = parts;
        Some(match (base, ours, theirs) {
            (Block::LineBlock(b), Block::LineBlock(o), Block::LineBlock(t)) => {
                Block::LineBlock(self.sequence(Three {
                    base: b.as_slice(),
                    ours: o,
                    theirs: t,
                }))
            }
            (Block::CodeBlock(b), Block::CodeBlock(o), Block::CodeBlock(t)) => {
                let attr = merge_attr(&b.0, &o.0, &t.0)?;
                let before = self.conflicts.len();
                let lines = Three {
                    base: b,
                    ours: o,
                    theirs: t,
                }
                .map(|code| code.1.split('\n').map(Line).collect::<Vec<_>>());
                let merged = self.sequence(SIDES.map(|side| lines.of(side).as_slice()));
                if self.conflicts.len() > before {
                    return None;
                }
                let lines: Vec<&str> = merged.iter().map(|line| line.0).collect();
                Block::code_block(attr, lines.join("\n").into())
            }
            (Block::BlockQuote(b), Block::BlockQuote(o), Block::BlockQuote(t)) => {
                Block::BlockQuote(self.blocks(b, o, t))
            }
            (Block::BulletList(b), Block::BulletList(o), Block::BulletList(t)) => {
                Block::BulletList(self.sequence(Three {
                    base: b.as_slice(),
                    ours: o,
                    theirs: t,
                }))
            }
            (Block::OrderedList(b), Block::OrderedList(o), Block::OrderedList(t)) => {
                let attr = pick(b.0, o.0, t.0)?;
                Block::ordered_list(
                    attr,
                    self.sequence(Three {
                        base: b.1.as_slice(),
                        ours: &o.1,
                        theirs: &t.1,
                    }),
                )
            }
            (Block::DefinitionList(b), Block::DefinitionList(o), Block::DefinitionList(t)) => {
                Block::DefinitionList(self.sequence(Three {
                    base: b.as_slice(),
                    ours: o,
                    theirs: t,
                }))
            }
            (Block::Table(b), Block::Table(o), Block::Table(t)) => {
                Block::Table(Box::new(self.table(b, o, t)?))
            }
            (Block::Figure(b), Block::Figure(o), Block::Figure(t)) => Block::figure(
                merge_attr(&b.0, &o.0, &t.0)?,
                self.caption(&b.1, &o.1, &t.1),
                self.blocks(&b.2, &o.2, &t.2),
            ),
            (Block::Div(b), Block::Div(o), Block::Div(t)) => {
                Block::div(merge_attr(&b.0, &o.0, &t.0)?, self.blocks(&b.1, &o.1, &t.1))
            }
            _ => return self.text_block(parts),
        })
    }

    fn text_block(&mut self, parts: Three<&Block>) -> Option<Block> {
        type Shell<'b> = (bool, Option<(i64, &'b Attr)>);
        fn split(block: &Block) -> Option<(Shell<'_>, &[Inline])> {
            Some(match block {
                Block::Plain(inlines) => ((false, None), inlines),
                Block::Para(inlines) => ((true, None), inlines),
                Block::Header(b) => ((false, Some((b.0, &b.1))), &b.2),
                _ => return None,
            })
        }
        let (base, base_text) = split(parts.base)?;
        let (ours, our_text) = split(parts.ours)?;
        let (theirs, their_text) = split(parts.theirs)?;
        let (is_para, header) = match (base.1, ours.1, theirs.1) {
            (Some(b), Some(o), Some(t)) => {
                let level = pick(b.0, o.0, t.0)?;
                (false, Some((level, merge_attr(b.1, o.1, t.1)?)))
            }
            _ => {
                let (is_para, header) = pick(base, ours, theirs)?;
                (is_para, header.map(|(level, attr)| (level, attr.clone())))
            }
        };
        let inlines = self.inlines(Three {
            base: base_text,
            ours: our_text,
            theirs: their_text,
        });
        Some(match header {
            Some((level, attr)) => Block::header(level, attr, inlines),
            None if is_para => Block::Para(inlines),
            None => Block::Plain(inlines),
        })
    }

    fn caption(&mut self, base: &Caption, ours: &Caption, theirs: &Caption) -> Caption {
        let short = match pick(&base.short, &ours.short, &theirs.short) {
            Some(short) => short.clone(),
            None => Some(self.inlines(Three {
                base: base.short.as_deref().unwrap_or(&[]),
                ours: ours.short.as_deref().unwrap_or(&[]),
                theirs: theirs.short.as_deref().unwrap_or(&[]),
            })),
        };
        Caption {
            short,
            long: self.blocks(&base.long, &ours.long, &theirs.long),
        }
    }

    fn meta(
        &mut self,
        base: &BTreeMap<Text, MetaValue>,
        ours: &BTreeMap<Text, MetaValue>,
        theirs: &BTreeMap<Text, MetaValue>,
    ) -> BTreeMap<Text, MetaValue> {
        let mut names: Vec<&Text> = ours.keys().chain(theirs.keys()).collect();
        names.sort_cold();
        names.dedup();
        let mut out = BTreeMap::new();
        for name in names {
            let values = Three { base, ours, theirs }.map(|map| map.get(name));
            let value = match pick(values.base, values.ours, values.theirs) {
                Some(value) => value.cloned(),
                None => Some(self.meta_value(values)),
            };
            if let Some(value) = value {
                out.insert(name.clone(), value);
            }
        }
        out
    }

    fn meta_value(&mut self, values: Three<Option<&MetaValue>>) -> MetaValue {
        use MetaValue::{MetaBlocks, MetaInlines, MetaMap};
        let empty = BTreeMap::new();
        match (values.base, values.ours, values.theirs) {
            (Some(MetaMap(b)), Some(MetaMap(o)), Some(MetaMap(t))) => {
                return MetaMap(self.meta(b, o, t));
            }
            (None, Some(MetaMap(o)), Some(MetaMap(t))) => return MetaMap(self.meta(&empty, o, t)),
            (Some(MetaInlines(b)), Some(MetaInlines(o)), Some(MetaInlines(t))) => {
                return MetaInlines(self.inlines(Three {
                    base: b,
                    ours: o,
                    theirs: t,
                }));
            }
            (Some(MetaBlocks(b)), Some(MetaBlocks(o)), Some(MetaBlocks(t))) => {
                return MetaBlocks(self.blocks(b, o, t));
            }
            _ => {}
        }
        let kind = match (values.base, values.ours, values.theirs) {
            (None, ..) => ConflictKind::InsertInsert,
            (_, Some(_), Some(_)) => ConflictKind::EditEdit,
            _ => ConflictKind::EditDelete,
        };
        let number = self.record(kind, values.map(meta_text));
        let inlines = values.map(|value| match value {
            None => Some(Vec::new()),
            Some(MetaInlines(inlines)) => Some(inlines.clone()),
            Some(MetaValue::MetaString(text)) => Some(vec![Inline::Str(text.clone())]),
            Some(_) => None,
        });
        if let (Some(base), Some(ours), Some(theirs)) = (inlines.base, inlines.ours, inlines.theirs)
        {
            let three = Three { base, ours, theirs };
            return MetaInlines(vec![inline_marker(number, kind, three)]);
        }
        let sides = [values.ours, values.base, values.theirs];
        let mut map = BTreeMap::new();
        for (name, value) in places::SIDE_KEYS.into_iter().zip(sides) {
            if let Some(value) = value {
                map.insert(name.into(), value.clone());
            }
        }
        let number = MetaValue::MetaString(number.to_string().into());
        map.insert(places::NUMBER.into(), number);
        MetaMap(map)
    }
}

fn meta_text(value: Option<&MetaValue>) -> String {
    match value {
        None => String::new(),
        Some(MetaValue::MetaString(text)) => text.to_string(),
        Some(MetaValue::MetaBool(flag)) => flag.to_string(),
        Some(MetaValue::MetaInlines(inlines)) => stringify(inlines).to_string(),
        Some(MetaValue::MetaBlocks(blocks)) => text_of(blocks),
        Some(MetaValue::MetaList(values)) => {
            let texts: Vec<String> = values.iter().map(|value| meta_text(Some(value))).collect();
            texts.join("\n")
        }
        Some(MetaValue::MetaMap(map)) => {
            let line = |(name, value)| format!("{name}: {}", meta_text(Some(value)));
            map.iter().map(line).collect::<Vec<_>>().join("\n")
        }
    }
}
