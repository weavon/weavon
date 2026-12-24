//! Rules 11 and 12: ghosts, drawings, the place of meta values, and the
//! draw order.

use std::collections::HashMap;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::SortCold as _;
use weavon_ast::align::Budget;
use weavon_scene::tree::{MetaPath, NodeKind, NodeRef, Slot};
use weavon_scene::{
    Attach, Content, DrawingContent, DrawingId, DrawingPlacement, FloatAnchor, ParaId, SceneDoc,
    SectionId, StoryId, StoryKind,
};

use crate::{AnchorAt, Drawn, Gap, Ghost, Linked, MetaPlaced, Step, TreeIx, Walk};

/// The state of an item of a story.
#[derive(Debug, Clone, Copy, Default)]
struct Item {
    /// A node of the mirror comes from the item.
    used: bool,
    ghost: bool,
    /// The first tree node that is drawn with the format of the item.
    drawn: Option<u32>,
    /// The nearest drawn items of the story before and after the item, with
    /// their tree nodes.
    before: Option<(usize, u32)>,
    after: Option<(usize, u32)>,
}

/// The items of all stories in one list.
struct Items<'s> {
    scene: &'s SceneDoc,
    /// In rising order.
    stories: Vec<StoryId>,
    /// The first item of each story, and the end.
    starts: Vec<usize>,
    list: Vec<Item>,
}

impl<'s> Items<'s> {
    fn new(scene: &'s SceneDoc) -> Self {
        let mut starts = vec![0];
        let mut end = 0;
        let stories: Vec<StoryId> = scene.story_ids().collect();
        for &story in &stories {
            end += scene.story(story).items().len();
            starts.push(end);
        }
        Self {
            scene,
            stories,
            starts,
            list: vec![Item::default(); end],
        }
    }

    fn position(&self, story: StoryId) -> usize {
        self.stories.partition_point(|&other| other < story)
    }

    fn range(&self, story: StoryId) -> std::ops::Range<usize> {
        let at = self.position(story);
        self.starts.copy_at(at)..self.starts.copy_at(at + 1)
    }

    fn para(&self, para: ParaId) -> usize {
        let place = self.scene.para_place(para);
        self.range(place.story).start + place.index as usize
    }

    /// The items that a node of the mirror comes from.
    fn attached(&self, attach: &Attach) -> Vec<usize> {
        match attach {
            Attach::Table { table } => {
                let (story, index) = self.scene.table_place(*table);
                vec![self.range(story).start + index as usize]
            }
            Attach::Drawing { drawing } => {
                let anchor = self.scene.drawing_anchor(*drawing);
                anchor.into_iter().map(|para| self.para(para)).collect()
            }
            _ => {
                let paras = self.scene.attach_paras(attach);
                paras.map(|para| self.para(para)).collect()
            }
        }
    }

    /// Sets the nearest drawn items of each item of a story.
    fn set_nearest(&mut self, story: std::ops::Range<usize>) {
        let mut last = None;
        for at in story.clone() {
            let item = self.list.at_mut(at);
            item.before = last;
            last = item.drawn.map(|t| (at, t)).or(last);
        }
        last = None;
        for at in story.rev() {
            let item = self.list.at_mut(at);
            item.after = last;
            last = item.drawn.map(|t| (at, t)).or(last);
        }
    }

    fn gap(&self, at: usize, linked: &Linked<'_, '_>) -> Option<Gap> {
        let item = self.list.at(at);
        match (item.before, item.after) {
            (Some((_, t)), _) => Some(gap_at(linked, t, 1)),
            (None, after) => after.map(|(_, t)| gap_at(linked, t, 0)),
        }
    }

    /// The tree node of the drawn item that is nearest to an item.
    fn nearest(&self, at: usize) -> Option<u32> {
        let item = self.list.at(at);
        let near = match (item.before, item.after) {
            (Some((b, _)), Some((a, _))) if a - at < at - b => item.after,
            (before, after) => before.or(after),
        };
        item.drawn.or(near.map(|(_, t)| t))
    }

    fn first_drawn(&self, story: StoryId) -> Option<u32> {
        let first = self.list.at(self.range(story)).first()?;
        first.drawn.or(first.after.map(|(_, t)| t))
    }

    fn anchor(&self, para: ParaId) -> Option<AnchorAt> {
        let item = self.list.at(self.para(para));
        match item.drawn {
            Some(ix) => Some(AnchorAt::Block { ix: TreeIx(ix) }),
            None => item.ghost.then_some(AnchorAt::Ghost { para }),
        }
    }
}

fn gap_at(linked: &Linked<'_, '_>, t: u32, offset: u32) -> Gap {
    let node = linked.nodes.at(t as usize);
    Gap {
        parent: node.parent.map(TreeIx),
        slot: node.slot,
        index: node.index + offset,
    }
}

/// `homes` has the gap for the ghosts of a story that has no drawn item.
pub(crate) fn finish(
    linked: &mut Linked<'_, '_>,
    homes: &[(StoryId, Gap)],
    meta_start: u32,
    budget: &mut Budget<'_>,
) {
    let scene = linked.scene;
    let mirror = scene.mirror();
    let mut items = Items::new(scene);
    let mut used_paras = 0;
    for attach in mirror.iter().filter_map(|node| node.attach.as_ref()) {
        for at in items.attached(attach) {
            let was_used = std::mem::replace(&mut items.list.at_mut(at).used, true);
            if !was_used && !matches!(attach, Attach::Table { .. }) {
                used_paras += 1;
            }
        }
    }
    for t in 0..meta_start {
        let source = linked.placed.at(t as usize).format.source();
        if let Some(attach) = source.and_then(|s| mirror.at(s.index()).attach.as_ref()) {
            for at in items.attached(attach) {
                items.list.at_mut(at).drawn.get_or_insert(t);
            }
        }
    }
    budget.spend(mirror.len() + meta_start as usize);
    let mut home = vec![None; items.stories.len()];
    for &(story, gap) in homes {
        *home.at_mut(items.position(story)) = Some(gap);
    }
    for (story, home) in scene.story_ids().zip(home) {
        if !matches!(
            scene.story(story).kind(),
            StoryKind::Body
                | StoryKind::TextBox { .. }
                | StoryKind::Cell { .. }
                | StoryKind::Note { .. }
        ) {
            continue;
        }
        let range = items.range(story);
        budget.spend(2 * range.len() + 1);
        items.set_nearest(range.clone());
        for (at, content) in range.zip(scene.story(story).items()) {
            let is_item = matches!(content, Content::Para { .. } | Content::Table { .. });
            if !is_item || items.list.at(at).used {
                continue;
            }
            if let Some(gap) = items.gap(at, linked).or(home) {
                items.list.at_mut(at).ghost = true;
                linked.ghosts.push(Ghost {
                    content: *content,
                    at: gap,
                });
            }
        }
    }
    let names: Vec<&str> = linked.doc.meta.0.keys().map(|k| k.as_str()).collect();
    for m in meta_start..linked.nodes.len() as u32 {
        let node = linked.nodes.at(m as usize);
        let (None, Slot::Meta { key }) = (node.parent, node.slot) else {
            continue;
        };
        let format = linked.placed.at(m as usize).format;
        let (Some(s), Some(name)) = (format.source(), names.get(key as usize)) else {
            continue;
        };
        let nodes = mirror.at(s.index()..mirror.at(s.index()).end.index());
        let first = nodes.iter().find_map(|node| match &node.attach {
            Some(Attach::Paras { pieces }) => Some(pieces.first().para),
            _ => None,
        });
        let after = first.and_then(|para| items.gap(items.para(para), linked));
        linked.meta.push(MetaPlaced {
            ix: TreeIx(m),
            path: MetaPath::key(*name),
            format,
            after: after.unwrap_or(Gap::TOP),
        });
    }
    drawings(linked, &items, used_paras, budget);
}

fn drawings(
    linked: &mut Linked<'_, '_>,
    items: &Items<'_>,
    used_paras: usize,
    budget: &mut Budget<'_>,
) {
    let scene = linked.scene;
    let ids: Vec<DrawingId> = scene.drawing_ids().collect();
    let position = |id: DrawingId| ids.partition_point(|&other| other < id);
    let mut prev_box: Vec<Option<DrawingId>> = vec![None; ids.len()];
    for &id in &ids {
        if let Some(next) = scene.next_text_box(id) {
            *prev_box.at_mut(position(next)) = Some(id);
        }
    }
    let chained = prev_box.iter().flatten().count();
    let stories = items.stories.iter();
    let used_stories: Vec<bool> = stories
        .map(|&story| {
            items
                .list
                .at(items.range(story))
                .iter()
                .any(|item| item.used)
        })
        .collect();
    budget.spend(2 * ids.len() + used_paras + 1);
    let mut out: Vec<(SectionId, u32, Drawn)> = Vec::new();
    for &id in &ids {
        let drawing = scene.drawing(id);
        let DrawingPlacement::Floating { floating } = &drawing.placement else {
            continue;
        };
        if matches!(
            scene.story(scene.drawing_owner(id)).kind(),
            StoryKind::Header | StoryKind::Footer
        ) {
            continue;
        }
        let z = floating.z.relative_height;
        if let FloatAnchor::Section { section } = floating.anchor {
            out.push((
                section,
                z,
                Drawn {
                    drawing: id,
                    anchor: AnchorAt::Section,
                },
            ));
            continue;
        }
        let Some(para) = scene.drawing_anchor(id) else {
            continue;
        };
        let anchor = match drawing.content {
            DrawingContent::TextBox { .. } => {
                let mut head = id;
                for _ in 0..=chained {
                    match prev_box.copy_at(position(head)) {
                        Some(p) if p != id => head = p,
                        _ => break,
                    }
                }
                let story = scene.text_box_story(head);
                let content = story.and_then(|s| items.first_drawn(s));
                match content {
                    Some(first) => Some(items.anchor(para).unwrap_or_else(|| {
                        let near = items.nearest(items.para(para));
                        AnchorAt::Block {
                            ix: TreeIx(near.unwrap_or(first)),
                        }
                    })),
                    None if !story.is_some_and(|s| used_stories.copy_at(items.position(s))) => {
                        items.anchor(para)
                    }
                    None => None,
                }
            }
            _ => items.anchor(para),
        };
        let Some(anchor) = anchor else { continue };
        let section = match anchor {
            AnchorAt::Block { ix } => linked.placed.at(ix.0 as usize).at.sections.first,
            AnchorAt::Ghost { para } => scene.para_section(para).unwrap_or(scene.first_section()),
            AnchorAt::Section => scene.first_section(),
        };
        out.push((
            section,
            z,
            Drawn {
                drawing: id,
                anchor,
            },
        ));
    }
    out.sort_cold_by_key(|&(section, z, _)| (section, z));
    linked.drawn_sections = out.iter().map(|&(s, _, _)| s).collect();
    linked.drawn = out.into_iter().map(|(_, _, d)| d).collect();
}

type GapKey = (Option<u32>, Slot);

/// The children of a slot, and the ghosts and the meta values between them.
#[derive(Default)]
struct Group {
    /// The index of the gap, and the number of the ghost. The numbers of the
    /// meta values follow the numbers of the ghosts.
    extras: Vec<(u32, usize)>,
    /// The number of extras that have their step.
    done: usize,
    /// The end of the last child.
    end: u32,
}

pub(crate) fn walk<'a, 't>(linked: &'a Linked<'_, 't>) -> Walk<'a, 't> {
    let meta_start = linked
        .nodes
        .iter()
        .position(|n| n.parent.is_none() && n.kind() == NodeKind::Meta)
        .unwrap_or(linked.nodes.len()) as u32;
    let mut groups: HashMap<GapKey, Group> = HashMap::new();
    let ghosts = linked.ghosts.iter().map(|ghost| ghost.at);
    let gaps = ghosts.chain(linked.meta.iter().map(|meta| meta.after));
    for (number, gap) in gaps.enumerate() {
        let group = groups
            .entry((gap.parent.map(|p| p.0), gap.slot))
            .or_default();
        group.extras.push((gap.index, number));
    }
    for group in groups.values_mut() {
        group.extras.sort_cold();
    }
    for node in linked.nodes.at(..meta_start as usize) {
        let group = groups.entry((node.parent, node.slot)).or_default();
        group.end = group.end.max(node.end);
    }
    let mut steps: Vec<Step<'a, 't>> = Vec::new();
    let mut open: Vec<(GapKey, u32)> = Vec::new();
    for i in 0..meta_start {
        while let Some(&(key, end)) = open.last() {
            if end > i {
                break;
            }
            flush(linked, groups.get_mut(&key), None, &mut steps);
            open.pop();
        }
        let node = &linked.nodes[i as usize];
        let key = (node.parent, node.slot);
        if open.last().map(|(k, _)| *k) != Some(key) {
            open.push((key, groups.get(&key).map_or(node.end, |group| group.end)));
        }
        flush(linked, groups.get_mut(&key), Some(node.index), &mut steps);
        push_block(linked, i as usize, &mut steps);
    }
    while let Some((key, _)) = open.pop() {
        flush(linked, groups.get_mut(&key), None, &mut steps);
    }
    let mut rest: Vec<(usize, GapKey)> = groups
        .iter()
        .filter_map(|(key, group)| Some((group.extras.get(group.done)?.1, *key)))
        .collect();
    rest.sort_cold_by_key(|&(number, _)| number);
    for (_, key) in rest {
        flush(linked, groups.get_mut(&key), None, &mut steps);
    }
    Walk {
        steps: steps.into_iter(),
    }
}

/// Adds the steps of the extras of a group up to the gap `limit`.
fn flush<'a, 't>(
    linked: &'a Linked<'_, 't>,
    group: Option<&mut Group>,
    limit: Option<u32>,
    steps: &mut Vec<Step<'a, 't>>,
) {
    let Some(group) = group else { return };
    while let Some(&(index, number)) = group.extras.get(group.done) {
        if limit.is_some_and(|limit| index > limit) {
            break;
        }
        group.done += 1;
        if let Some(ghost) = linked.ghosts.get(number) {
            steps.push(Step::Ghost { ghost });
            continue;
        }
        let meta = linked.meta.at(number - linked.ghosts.len());
        steps.push(Step::Meta { meta });
        let m = meta.ix.0 as usize;
        for i in m + 1..linked.nodes.at(m).end as usize {
            push_block(linked, i, steps);
        }
    }
}

fn push_block<'a, 't>(linked: &'a Linked<'_, 't>, i: usize, steps: &mut Vec<Step<'a, 't>>) {
    if let NodeRef::Block(block) = linked.nodes.at(i).node {
        steps.push(Step::Block {
            ix: TreeIx(i as u32),
            block,
            placed: linked.placed.at(i),
        });
    }
}
