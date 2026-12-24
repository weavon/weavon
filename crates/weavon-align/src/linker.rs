//! The driver of the link: the sequences of rules 2 to 8, the containers of
//! rule 10 and the meta values of rule 12, on an explicit work list.

use std::hash::{DefaultHasher, Hash, Hasher};
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::SortCold as _;
use weavon_ast::align::Budget;
use weavon_ast::{Block, Pandoc};
use weavon_scene::tokens::{LeafTokens, node_tokens};
use weavon_scene::tree::{self, NodeKind, NodeRef, Slot, TreeNode};
use weavon_scene::{Attach, BlockKey, NodeIx, NoteId, Role, RunKind, SceneDoc, StoryId, StoryKind};

use crate::inline::link_leaf;
use crate::seq::{Alignment, align};
use crate::similar::{Bag, How, Rarity, Side, Units};
use crate::{
    At, Class, Format, Gap, LinkWarning, Linked, Placed, SectionSpan, StoryRef, StorySpan,
};

mod table;

pub(crate) fn run<'s, 't>(scene: &'s SceneDoc, doc: &'t Pandoc, max_bytes: u64) -> Linked<'s, 't> {
    let mut check = || true;
    let budget = Budget::new(usize::try_from(max_bytes).unwrap_or(usize::MAX), &mut check);
    let nodes = tree::nodes(doc);
    let mut linker = Linker::new(scene, nodes, budget);
    linker.link_all(doc);
    linker.finish(doc)
}

#[derive(Debug, Clone, Copy, Default)]
struct SrcAt {
    sections: Option<SectionSpan>,
    story: Option<StorySpan>,
}

impl SrcAt {
    fn merge(self, other: Self) -> Self {
        let sections = match (self.sections, other.sections) {
            (Some(a), Some(b)) => Some(merge_sections(a, b)),
            (a, b) => a.or(b),
        };
        let story = match (self.story, other.story) {
            (Some(a), Some(b)) => Some(merge_stories(a, b)),
            (a, b) => a.or(b),
        };
        Self { sections, story }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Ctx {
    at: At,
    class: Class,
}

enum Job {
    Blocks {
        src: Vec<u32>,
        tree: Vec<u32>,
        ctx: Ctx,
    },
    Children {
        src: Option<u32>,
        tree: u32,
        ctx: Ctx,
    },
}

/// The units of a sequence: blocks, or units of rule 10 (a list item, a note,
/// a table row or column, a definition).
#[derive(Default)]
struct UnitList {
    keys: Vec<u64>,
    roles: Vec<Role>,
    /// The nodes of all units.
    members: Vec<u32>,
    /// The end of each unit in `members`.
    ends: Vec<usize>,
}

impl UnitList {
    /// Ends the unit that has the members after the last end.
    fn end(&mut self, key: u64, role: Role) {
        self.keys.push(key);
        self.roles.push(role);
        self.ends.push(self.members.len());
    }

    fn members(&self, unit: usize) -> &[u32] {
        let start = unit
            .checked_sub(1)
            .map_or(0, |last| self.ends.copy_at(last));
        self.members.at(start..self.ends.copy_at(unit))
    }

    fn units(&self) -> Units<'_> {
        Units {
            keys: &self.keys,
            roles: &self.roles,
        }
    }
}

type Groups = Vec<(Slot, Vec<u32>)>;

/// The groups whose slot is of the kind of `like`.
fn pick(groups: &Groups, like: Slot) -> Groups {
    let kind = std::mem::discriminant(&like);
    groups
        .iter()
        .filter(|(slot, _)| std::mem::discriminant(slot) == kind)
        .cloned()
        .collect()
}

fn members(groups: Groups) -> Vec<u32> {
    groups
        .into_iter()
        .flat_map(|(_, members)| members)
        .collect()
}

fn key_of(members: &[u32], keys: &[u64]) -> u64 {
    combine(members.iter().map(|&m| keys.copy_at(m as usize)))
}

/// What the link reads from a node of the tree or of the mirror.
struct NodeView {
    end: u32,
    slot: Slot,
    transparent: bool,
}

fn view(scene: &SceneDoc, nodes: &[TreeNode<'_>], side: Side, u: u32) -> NodeView {
    match side {
        Side::Tree => {
            let node = nodes.at(u as usize);
            NodeView {
                end: node.end,
                slot: node.slot,
                transparent: node.is_transparent(),
            }
        }
        Side::Source => {
            let node = scene.mirror().at(u as usize);
            NodeView {
                end: node.end.index() as u32,
                slot: node.slot,
                transparent: node.transparent,
            }
        }
    }
}

pub(crate) struct Linker<'s, 't, 'c> {
    scene: &'s SceneDoc,
    nodes: Vec<TreeNode<'t>>,
    tree_keys: Vec<u64>,
    src_keys: Vec<u64>,
    src_ix: Vec<NodeIx>,
    tokens: Vec<Option<LeafTokens>>,
    tree_bags: Vec<Option<Bag>>,
    src_bags: Vec<Option<Bag>>,
    rarity: Rarity,
    src_at: Vec<SrcAt>,
    /// The class, the key and the index of each block of the mirror, sorted.
    by_class: Vec<(Class, u64, u32)>,
    placed: Vec<Option<Placed>>,
    inline: Vec<Option<crate::InlineLink>>,
    /// The gap for the ghosts of a story that has no drawn item. The last
    /// entry of a story applies.
    homes: Vec<(StoryId, Gap)>,
    jobs: Vec<Job>,
    budget: Budget<'c>,
    stopped: bool,
    meta_start: u32,
}

fn key64(key: BlockKey) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

fn combine(keys: impl IntoIterator<Item = u64>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for key in keys {
        key.hash(&mut hasher);
    }
    hasher.finish()
}

fn story_ref(scene: &SceneDoc, mut story: StoryId) -> Option<StoryRef> {
    for _ in 0..=scene.mirror().len() + 1 {
        match scene.story(story).kind() {
            StoryKind::Body => return Some(StoryRef::Body),
            StoryKind::TextBox { drawing } => return Some(StoryRef::TextBox { drawing }),
            StoryKind::Cell { table, .. } => story = scene.table_place(table).0,
            _ => return None,
        }
    }
    None
}

fn own_at(scene: &SceneDoc, attach: &Attach) -> (SrcAt, Option<Class>) {
    let one = |story: StoryId, sections: Option<SectionSpan>| {
        let at = SrcAt {
            sections,
            story: story_ref(scene, story).map(|story| StorySpan::One { story }),
        };
        (at, Some(Class::of(scene.story(story).kind())))
    };
    match attach {
        Attach::Paras { pieces } => {
            let mut at = SrcAt::default();
            for piece in pieces.get() {
                let place = scene.para_place(piece.para);
                let sections = scene.para_section(piece.para).map(SectionSpan::one);
                at = at.merge(one(place.story, sections).0);
            }
            let first = scene.para_place(pieces.first().para).story;
            (at, Some(Class::of(scene.story(first).kind())))
        }
        Attach::Table { table } => one(scene.table_place(*table).0, None),
        Attach::Drawing { drawing } => {
            let sections = scene
                .drawing_anchor(*drawing)
                .and_then(|para| scene.para_section(para))
                .map(SectionSpan::one);
            one(scene.drawing_owner(*drawing), sections)
        }
        _ => (SrcAt::default(), None),
    }
}

impl<'s, 't, 'c> Linker<'s, 't, 'c> {
    fn new(scene: &'s SceneDoc, nodes: Vec<TreeNode<'t>>, mut budget: Budget<'c>) -> Self {
        let mirror = scene.mirror();
        let tokens: Vec<Option<LeafTokens>> = nodes
            .iter()
            .map(|node| {
                if node.is_leaf() {
                    node_tokens(node)
                } else {
                    None
                }
            })
            .collect();
        let token_bytes: usize = tokens.iter().flatten().map(LeafTokens::bytes).sum();
        budget.spend(
            nodes.len() * (size_of::<TreeNode<'_>>() + size_of::<Placed>() + 96)
                + mirror.len() * 96
                + token_bytes,
        );
        let tree_bags = tokens
            .iter()
            .map(|t| t.as_ref().map(|t| Bag::of_text(t.text(), &mut budget)))
            .collect();
        let src_bags: Vec<Option<Bag>> = (0..mirror.len())
            .map(|i| {
                scene
                    .node_ix(i)
                    .and_then(|ix| scene.leaf(ix))
                    .map(|leaf| Bag::of_text(leaf.tokens().text(), &mut budget))
            })
            .collect();
        let rarity = Rarity::new(src_bags.iter().flatten());
        let mut src_at = vec![SrcAt::default(); mirror.len()];
        let mut src_class: Vec<Option<Class>> = vec![None; mirror.len()];
        let mut own_class = vec![false; mirror.len()];
        for (i, node) in mirror.iter().enumerate() {
            if let Some(attach) = &node.attach {
                let (at, class) = own_at(scene, attach);
                *src_at.at_mut(i) = at;
                *src_class.at_mut(i) = class;
                *own_class.at_mut(i) = class.is_some();
            }
        }
        for i in (0..mirror.len()).rev() {
            if let Some(parent) = mirror[i].parent {
                let p = parent.index();
                *src_at.at_mut(p) = src_at.at(p).merge(src_at.copy_at(i));
                if !own_class.copy_at(p) && src_class.at(i).is_some() {
                    *src_class.at_mut(p) = src_class.copy_at(i);
                }
            }
        }
        budget.spend(mirror.len() * 4);
        let src_keys: Vec<u64> = mirror.iter().map(|n| key64(n.key)).collect();
        let mut by_class = Vec::new();
        for (i, node) in mirror.iter().enumerate() {
            if node.kind == NodeKind::Block
                && let Some(class) = src_class.copy_at(i)
            {
                by_class.push((class, src_keys.copy_at(i), i as u32));
            }
        }
        by_class.sort_cold();
        let meta_start = nodes
            .iter()
            .position(|n| n.parent.is_none() && n.kind() == NodeKind::Meta)
            .unwrap_or(nodes.len()) as u32;
        let len = nodes.len();
        Self {
            scene,
            tree_keys: nodes.iter().map(|n| key64(n.key)).collect(),
            nodes,
            src_keys,
            src_ix: (0..mirror.len()).filter_map(|i| scene.node_ix(i)).collect(),
            tokens,
            tree_bags,
            src_bags,
            rarity,
            src_at,
            by_class,
            placed: vec![None; len],
            inline: vec![None; len],
            homes: vec![(scene.body(), Gap::TOP)],
            jobs: Vec::new(),
            budget,
            stopped: false,
            meta_start,
        }
    }

    fn top_ctx(&self) -> Ctx {
        Ctx {
            at: At {
                sections: SectionSpan {
                    first: self.scene.first_section(),
                    last: self
                        .scene
                        .section_id(self.scene.sections().len().saturating_sub(1))
                        .unwrap_or(self.scene.first_section()),
                },
                stories: StorySpan::One {
                    story: StoryRef::Body,
                },
            },
            class: Class::Body,
        }
    }

    fn link_all(&mut self, doc: &Pandoc) {
        let ctx = self.top_ctx();
        let tree_top: Vec<u32> = (0..self.meta_start)
            .filter(|&i| self.nodes.at(i as usize).parent.is_none())
            .collect();
        let src_top: Vec<u32> = self
            .scene
            .mirror()
            .iter()
            .enumerate()
            .filter(|(_, n)| n.parent.is_none() && n.kind == NodeKind::Block)
            .map(|(i, _)| i as u32)
            .collect();
        self.jobs.push(Job::Blocks {
            src: src_top,
            tree: tree_top,
            ctx,
        });
        let names: Vec<&str> = doc.meta.0.keys().map(|k| k.as_str()).collect();
        for m in self.meta_start..self.nodes.len() as u32 {
            let node = self.nodes.at(m as usize);
            let Slot::Meta { key } = node.slot else {
                continue;
            };
            if node.parent.is_some() {
                continue;
            }
            let source = names
                .get(key as usize)
                .and_then(|name| self.scene.meta_root(name))
                .map(|ix| ix.index() as u32);
            self.link_one(m, source, ctx);
        }
        while let Some(job) = self.jobs.pop() {
            if self.budget.is_empty() || self.budget.stopped() {
                self.stopped = true;
                break;
            }
            match job {
                Job::Blocks { src, tree, ctx } => self.blocks(&src, &tree, ctx),
                Job::Children { src, tree, ctx } => self.children(src, tree, ctx),
            }
        }
    }

    /// Links a node that has its own place and no sequence.
    fn link_one(&mut self, t: u32, source: Option<u32>, ctx: Ctx) {
        let (format, at) = match source {
            Some(s) => {
                let equal = self.src_keys.at(s as usize) == self.tree_keys.at(t as usize);
                let format = if equal {
                    self.unchanged(s)
                } else {
                    self.edited(s)
                };
                (format, self.resolve(s, ctx))
            }
            None => (self.new_format(self.nodes.at(t as usize).role), ctx.at),
        };
        self.set(t, format, at);
        self.descend(t, ctx);
    }

    fn node_ix(&self, s: u32) -> NodeIx {
        self.src_ix.copy_at(s as usize)
    }

    fn unchanged(&self, s: u32) -> Format {
        Format::Unchanged {
            source: self.node_ix(s),
        }
    }

    fn edited(&self, s: u32) -> Format {
        Format::Edited {
            source: self.node_ix(s),
        }
    }

    fn new_format(&self, role: Role) -> Format {
        Format::New {
            role,
            style: self.scene.style_id_for(role),
        }
    }

    fn set(&mut self, t: u32, format: Format, at: At) {
        let custom_style = self
            .nodes
            .at(t as usize)
            .custom_style
            .and_then(|name| self.scene.style_named(name));
        *self.placed.at_mut(t as usize) = Some(Placed {
            format,
            at,
            custom_style,
        });
    }

    fn resolve(&self, s: u32, ctx: Ctx) -> At {
        let src = self.src_at.copy_at(s as usize);
        clamp(
            At {
                sections: src.sections.unwrap_or(ctx.at.sections),
                stories: src.story.unwrap_or(ctx.at.stories),
            },
            ctx,
        )
    }

    fn flatten(&mut self, side: Side, units: &[u32], divs: &mut Vec<u32>) -> Vec<u32> {
        let mut out = Vec::with_capacity(units.len());
        let mut stack: Vec<u32> = units.iter().rev().copied().collect();
        while let Some(u) = stack.pop() {
            if self.view(side, u).transparent {
                divs.push(u);
                stack.extend(self.child_list(side, u).into_iter().rev());
            } else {
                out.push(u);
            }
        }
        self.budget.spend(out.len() + divs.len());
        out
    }

    fn view(&self, side: Side, u: u32) -> NodeView {
        view(self.scene, &self.nodes, side, u)
    }

    fn child_list(&self, side: Side, u: u32) -> Vec<u32> {
        let end = self.view(side, u).end;
        let mut out = Vec::new();
        let mut next = u + 1;
        while next < end {
            out.push(next);
            next = self.view(side, next).end;
        }
        out
    }

    fn groups(&self, side: Side, u: u32) -> Groups {
        let mut out: Groups = Vec::new();
        for child in self.child_list(side, u) {
            let slot = self.view(side, child).slot;
            match out.last_mut() {
                Some((last, members)) if *last == slot => members.push(child),
                _ => out.push((slot, vec![child])),
            }
        }
        out
    }

    fn blocks(&mut self, src: &[u32], tree: &[u32], ctx: Ctx) {
        let mut tree_divs = Vec::new();
        let src = self.flatten(Side::Source, src, &mut Vec::new());
        let tree = self.flatten(Side::Tree, tree, &mut tree_divs);
        let mirror = self.scene.mirror();
        let mut src_units = UnitList::default();
        for &s in &src {
            src_units.members.push(s);
            src_units.end(
                self.src_keys.copy_at(s as usize),
                mirror.at(s as usize).role,
            );
        }
        let mut tree_units = UnitList::default();
        for &t in &tree {
            tree_units.members.push(t);
            tree_units.end(
                self.tree_keys.copy_at(t as usize),
                self.nodes.at(t as usize).role,
            );
        }
        self.budget.spend(4 * (src.len() + tree.len()) + 1);
        let alignment = self.align_units(&src_units, &tree_units);
        self.place(&src, &tree, &alignment, ctx);
        for &d in tree_divs.iter().rev() {
            let at = self
                .child_list(Side::Tree, d)
                .iter()
                .filter_map(|&child| self.placed.at(child as usize).as_ref())
                .map(|placed| placed.at)
                .reduce(merge_at);
            let role = self.nodes.at(d as usize).role;
            self.set(d, Format::New { role, style: None }, at.unwrap_or(ctx.at));
        }
        for &t in &tree {
            let child_ctx = Ctx {
                at: self.placed.at(t as usize).as_ref().map_or(ctx.at, |p| p.at),
                class: ctx.class,
            };
            self.descend(t, child_ctx);
        }
    }

    /// Rules 3 (second scope), 7 and 8 for the units of one sequence.
    fn place(&mut self, src: &[u32], tree: &[u32], alignment: &Alignment, ctx: Ctx) {
        let n = tree.len();
        let mut pos: Vec<Option<u32>> = vec![None; n];
        for &(s, t) in &alignment.positional {
            *pos.at_mut(t as usize) = Some(s);
        }
        let mut prev: Vec<Option<(u32, At)>> = vec![None; n];
        let mut last: Option<(u32, At)> = None;
        for u in 0..n {
            *prev.at_mut(u) = last;
            if let Some(s) = pos.copy_at(u) {
                last = Some((src.copy_at(s as usize), self.resolve(src[s as usize], ctx)));
            }
        }
        let mut next: Option<(u32, At)> = None;
        let mut at_of: Vec<At> = vec![ctx.at; n];
        let mut anchor: Vec<Option<u32>> = vec![None; n];
        for u in (0..n).rev() {
            if let Some(s) = pos.copy_at(u) {
                let at = self.resolve(src.copy_at(s as usize), ctx);
                *at_of.at_mut(u) = at;
                next = Some((src[s as usize], at));
                continue;
            }
            let at = match (prev.copy_at(u), next) {
                (None, None) => At {
                    sections: SectionSpan::one(ctx.at.sections.first),
                    stories: ctx.at.stories,
                },
                (Some((_, l)), None) => At {
                    sections: SectionSpan::one(l.sections.last),
                    stories: l.stories,
                },
                (None, Some((_, r))) => At {
                    sections: SectionSpan::one(r.sections.first),
                    stories: r.stories,
                },
                (Some((_, l)), Some((_, r))) => At {
                    sections: SectionSpan::one(r.sections.first),
                    stories: if l.stories == r.stories {
                        l.stories
                    } else {
                        ctx.at.stories
                    },
                },
            };
            *at_of.at_mut(u) = clamp(at, ctx);
            *anchor.at_mut(u) = prev.at(u).or(next).map(|(s, _)| s);
        }
        self.budget.spend(3 * n + 1);
        for (u, &t) in tree.iter().enumerate() {
            let format = match alignment.pairs.copy_at(u) {
                Some((s, How::Chain | How::Key)) => self.unchanged(src.copy_at(s as usize)),
                Some((s, How::Edited)) => self.edited(src.copy_at(s as usize)),
                None => {
                    let class = match at_of.at(u).stories {
                        StorySpan::One {
                            story: StoryRef::TextBox { .. },
                        } => Class::TextBox,
                        _ => ctx.class,
                    };
                    match self.nearest(
                        class,
                        self.tree_keys.copy_at(t as usize),
                        anchor.at(u).unwrap_or(0),
                    ) {
                        Some(s) => self.unchanged(s),
                        None => self.new_format(self.nodes.at(t as usize).role),
                    }
                }
            };
            self.set(t, format, at_of.copy_at(u));
        }
    }

    /// Rule 3, second scope.
    fn nearest(&mut self, class: Class, key: u64, anchor: u32) -> Option<u32> {
        let order = |&(c, k, _): &(Class, u64, u32)| (c, k).cmp(&(class, key));
        let start = self.by_class.partition_point(|entry| order(entry).is_lt());
        let end = self.by_class.partition_point(|entry| order(entry).is_le());
        let list = self.by_class.at(start..end);
        if list.is_empty() {
            return None;
        }
        self.budget
            .spend(64 - (list.len() as u64).leading_zeros() as usize + 1);
        let k = list.partition_point(|&(_, _, s)| s < anchor);
        let after = list.get(k).map(|&(_, _, s)| s);
        let before = k.checked_sub(1).map(|k| list.at(k).2);
        match (before, after) {
            (Some(b), Some(a)) if a - anchor < anchor - b => Some(a),
            (Some(b), _) => Some(b),
            (None, a) => a,
        }
    }

    fn descend(&mut self, t: u32, ctx: Ctx) {
        let source = self
            .placed
            .at(t as usize)
            .as_ref()
            .and_then(|p| p.format.source())
            .map(|ix| ix.index() as u32);
        let node = self.nodes.at(t as usize);
        if node.is_leaf()
            && let Some(s) = source
            && let Some(tokens) = self.tokens.at(t as usize)
            && let Some(leaf) = self
                .scene
                .node_ix(s as usize)
                .and_then(|ix| self.scene.leaf(ix))
        {
            let first = ctx.at.sections.first;
            *self.inline.at_mut(t as usize) =
                Some(link_leaf(self.scene, tokens, leaf, first, &mut self.budget));
        }
        if node.end > t + 1 || matches!(node.node, NodeRef::Block(Block::Table(_))) {
            self.jobs.push(Job::Children {
                src: source,
                tree: t,
                ctx,
            });
        }
    }

    fn children(&mut self, src: Option<u32>, t: u32, ctx: Ctx) {
        let tree_groups = self.groups(Side::Tree, t);
        let src_groups = src
            .map(|s| self.groups(Side::Source, s))
            .unwrap_or_default();
        self.budget.spend(tree_groups.len() + src_groups.len() + 1);
        match self.nodes.at(t as usize).node {
            NodeRef::Block(Block::Table(table)) => {
                let rows: Vec<u32> = tree::table_rows(table)
                    .map(|row| row.cells.len() as u32)
                    .collect();
                self.table(src, t, &rows, &tree_groups, &src_groups, ctx);
            }
            NodeRef::Block(Block::DefinitionList(_)) => {
                self.definitions(&tree_groups, &src_groups, ctx);
            }
            _ => {}
        }
        for slot in [
            Slot::Top,
            Slot::Blocks,
            Slot::Caption,
            Slot::Meta { key: 0 },
        ] {
            let tree = members(pick(&tree_groups, slot));
            if !tree.is_empty() {
                let src = members(pick(&src_groups, slot));
                self.jobs.push(Job::Blocks { src, tree, ctx });
            }
        }
        let item = Slot::Item { item: 0 };
        self.unit_jobs(&pick(&tree_groups, item), &pick(&src_groups, item), ctx);
        let note = Slot::Note { note: 0 };
        let (tree_notes, src_notes) = (pick(&tree_groups, note), pick(&src_groups, note));
        let note_ctx = Ctx {
            class: Class::Note,
            ..ctx
        };
        let pairs = self.unit_jobs(&tree_notes, &src_notes, note_ctx);
        for (pair, &(slot, _)) in pairs.into_iter().zip(&tree_notes) {
            if let (Some((j, _)), Some(s)) = (pair, src)
                && let Slot::Note { note } = src_notes.at(j as usize).0
                && let Some(note) = nth_note(self.scene, s, note)
            {
                self.homes
                    .push((self.scene.note_story(note), Gap::start(t, slot)));
            }
        }
    }

    fn unit_jobs(&mut self, tree: &Groups, src: &Groups, ctx: Ctx) -> Vec<Option<(u32, How)>> {
        if tree.is_empty() {
            return Vec::new();
        }
        let units = |groups: &Groups, keys: &[u64]| {
            let mut units = UnitList::default();
            for (_, members) in groups {
                units.members.extend_from_slice(members);
                units.end(key_of(members, keys), Role::Body);
            }
            units
        };
        let src_units = units(src, &self.src_keys);
        let pairs = self
            .align_units(&src_units, &units(tree, &self.tree_keys))
            .pairs;
        for (pair, (_, members)) in pairs.iter().zip(tree) {
            self.jobs.push(Job::Blocks {
                src: pair.map_or(Vec::new(), |(s, _)| src_units.members(s as usize).to_vec()),
                tree: members.clone(),
                ctx,
            });
        }
        pairs
    }

    /// Rules 2 to 6 on two lists of units.
    fn align_units(&mut self, src: &UnitList, tree: &UnitList) -> Alignment {
        let (scene, nodes) = (self.scene, &self.nodes);
        let (src_bags, tree_bags) = (&self.src_bags, &self.tree_bags);
        let mut bags = |side: Side, u: u32, budget: &mut Budget<'_>| {
            let (units, store) = match side {
                Side::Source => (src, src_bags),
                Side::Tree => (tree, tree_bags),
            };
            let mut parts: Vec<Bag> = units
                .members(u as usize)
                .iter()
                .map(|&m| node_bag(scene, nodes, side, m, store, budget))
                .collect();
            match parts.pop() {
                Some(bag) if parts.is_empty() => bag,
                last => Bag::union(parts.iter().chain(&last)),
            }
        };
        align(
            &src.units(),
            &tree.units(),
            &mut bags,
            &self.rarity,
            &mut self.budget,
        )
    }

    fn finish(mut self, doc: &'t Pandoc) -> Linked<'s, 't> {
        let ctx = self.top_ctx();
        let mut placed: Vec<Placed> = Vec::with_capacity(self.nodes.len());
        for i in 0..self.nodes.len() {
            let fallback = self
                .nodes
                .at(i)
                .parent
                .and_then(|p| placed.get(p as usize).map(|p: &Placed| p.at))
                .unwrap_or(ctx.at);
            let item = self.placed[i].take().unwrap_or_else(|| Placed {
                format: self.new_format(self.nodes[i].role),
                at: fallback,
                custom_style: None,
            });
            placed.push(item);
        }
        let mut top = ctx.at.sections.first;
        for item in placed.iter_mut().take(self.meta_start as usize) {
            let span = &mut item.at.sections;
            if span.first < top {
                span.first = top;
                span.last = span.last.max(top);
            }
            top = span.first;
        }
        let mut warnings = Vec::new();
        if self.stopped || self.budget.is_empty() {
            warnings.push(LinkWarning {
                name: "scene-link-budget",
                detail:
                    "the link is above its budget, so the remaining blocks have no source format"
                        .into(),
            });
        }
        let mut linked = Linked {
            scene: self.scene,
            doc,
            nodes: self.nodes,
            placed,
            inline: self.inline,
            ghosts: Vec::new(),
            drawn: Vec::new(),
            drawn_sections: Vec::new(),
            meta: Vec::new(),
            warnings,
            steps: 0,
        };
        crate::draw::finish(&mut linked, &self.homes, self.meta_start, &mut self.budget);
        linked.steps = self.budget.spent();
        linked
    }
}

fn clamp(mut at: At, ctx: Ctx) -> At {
    let (lo, hi) = (ctx.at.sections.first, ctx.at.sections.last);
    at.sections.first = at.sections.first.clamp(lo, hi);
    at.sections.last = at.sections.last.clamp(at.sections.first, hi);
    at
}

fn merge_sections(a: SectionSpan, b: SectionSpan) -> SectionSpan {
    SectionSpan {
        first: a.first.min(b.first),
        last: a.last.max(b.last),
    }
}

fn merge_stories(a: StorySpan, b: StorySpan) -> StorySpan {
    if a == b { a } else { StorySpan::Mixed }
}

fn merge_at(a: At, b: At) -> At {
    At {
        sections: merge_sections(a.sections, b.sections),
        stories: merge_stories(a.stories, b.stories),
    }
}

/// The `n`-th note reference of the paragraphs of a node of the mirror.
fn nth_note(scene: &SceneDoc, s: u32, n: u32) -> Option<NoteId> {
    let Some(Attach::Paras { pieces }) = &scene.mirror().get(s as usize)?.attach else {
        return None;
    };
    pieces
        .get()
        .iter()
        .flat_map(|piece| {
            let runs = &scene.para(piece.para).runs;
            let range = piece.runs.start as usize..(piece.runs.end as usize).min(runs.len());
            runs.get(range).unwrap_or(&[]).iter()
        })
        .filter_map(|run| match run.kind {
            RunKind::NoteRef { note } => Some(note),
            _ => None,
        })
        .nth(n as usize)
}

fn node_bag(
    scene: &SceneDoc,
    nodes: &[TreeNode<'_>],
    side: Side,
    u: u32,
    store: &[Option<Bag>],
    budget: &mut Budget<'_>,
) -> Bag {
    if let Some(bag) = store.at(u as usize) {
        budget.spend(bag.tokens().len() + 1);
        return bag.clone();
    }
    let end = view(scene, nodes, side, u).end;
    let parts: Vec<&Bag> = (u + 1..end)
        .filter_map(|i| store.at(i as usize).as_ref())
        .collect();
    budget.spend(parts.iter().map(|b| b.tokens().len()).sum::<usize>() + (end - u) as usize);
    Bag::union(parts)
}
