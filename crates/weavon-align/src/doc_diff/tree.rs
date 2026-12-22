//! The walk over two document trees.

use std::cell::OnceCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

use weavon_ast::align::Budget;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::walk::{Visitor, query};
use weavon_ast::{Attr, Block, Cell, Inline, MetaValue, Pandoc, Table, Text};
use weavon_scene::Role;
use weavon_scene::tokens::node_tokens;
use weavon_scene::tree::{NodeRef, Slot, TreeNode, children};

use super::moves::{Leftovers, TextHunk};
use super::text::{Words, text_diff};
use super::{Change, ChangeType, Unit};
use crate::address::{Address, Step, meta_names, node_address};
use crate::compare::{CompareError, CompareLimits, cap, stable_hash};
use crate::pairing::{Stretch, pair_sequences, stretches};
use crate::similar::{Bag, Rarity};

const PAIR_PERCENT: u32 = 40;
const KEPT_PERCENT: usize = 25;

/// One document, with a key and a bag of words for each node.
pub(super) struct Side<'t> {
    pub(super) nodes: Vec<TreeNode<'t>>,
    names: Vec<Option<&'t Text>>,
    keys: Vec<u64>,
    bags: Vec<Bag>,
}

impl<'t> Side<'t> {
    pub(super) fn new(
        doc: &'t Pandoc,
        nodes: Vec<TreeNode<'t>>,
        limits: &CompareLimits,
        budget: &mut Budget<'_>,
    ) -> Result<Self, CompareError> {
        let mut bytes = 0usize;
        let mut bags = Vec::with_capacity(nodes.len());
        for node in &nodes {
            let bag = match node_tokens(node) {
                Some(tokens) => {
                    bytes = bytes.saturating_add(tokens.text().len());
                    cap("bytes of text", bytes, limits.max_text_bytes)?;
                    Bag::of_text(tokens.text(), budget)
                }
                None => Bag::default(),
            };
            bags.push(bag);
        }
        // A `BlockKey` holds no note body, so this key adds it.
        let mut keys = vec![0; nodes.len()];
        for index in (0..nodes.len()).rev() {
            let mut hasher = DefaultHasher::new();
            nodes.at(index).key.hash(&mut hasher);
            for child in children(&nodes, index as u32) {
                keys.at(child as usize).hash(&mut hasher);
            }
            *keys.at_mut(index) = hasher.finish();
        }
        let names = meta_names(doc, &nodes);
        Ok(Self {
            nodes,
            names,
            keys,
            bags,
        })
    }

    pub(super) fn node(&self, index: u32) -> &TreeNode<'t> {
        self.nodes.at(index as usize)
    }

    pub(super) fn key(&self, index: u32) -> u64 {
        self.keys.copy_at(index as usize)
    }

    pub(super) fn address(&self, index: u32) -> Address {
        node_address(&self.nodes, &self.names, index)
    }

    pub(super) fn text(&self, members: &[u32]) -> String {
        let mut out = String::new();
        for &member in members {
            for index in member..self.node(member).end {
                let node = self.node(index);
                if !node.is_leaf() {
                    continue;
                }
                let words = Words::of(node);
                if !words.keys.is_empty() {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&words.text(words.all()));
                }
            }
        }
        out
    }

    fn bag(&self, members: &[u32], budget: &mut Budget<'_>) -> Bag {
        let leaves = members.iter().flat_map(|&member| {
            self.bags
                .at(member as usize..self.node(member).end as usize)
        });
        let bag = Bag::union(leaves);
        budget.spend(bag.tokens().len() + 1);
        bag
    }

    fn slots(&self, index: u32) -> Vec<(Slot, Vec<u32>)> {
        let mut out: Vec<(Slot, Vec<u32>)> = Vec::new();
        for child in children(&self.nodes, index) {
            let slot = self.node(child).slot;
            match out.last_mut() {
                Some((last, members)) if *last == slot => members.push(child),
                _ => out.push((slot, vec![child])),
            }
        }
        out
    }

    pub(super) fn meta_name(&self, index: u32) -> Option<&'t Text> {
        self.names.copy_at(index as usize)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Part {
    pub(super) unit: Unit,
    pub(super) role: Role,
    pub(super) key: u64,
    pub(super) members: Vec<u32>,
    pub(super) address: Address,
    bag: OnceCell<Bag>,
}

impl Part {
    pub(super) fn new(
        side: &Side<'_>,
        unit: Unit,
        role: Role,
        members: Vec<u32>,
        address: Address,
    ) -> Self {
        let key = combine(members.iter().map(|&member| side.key(member)));
        Self {
            unit,
            role,
            key,
            members,
            address,
            bag: OnceCell::new(),
        }
    }

    pub(super) fn bag(&self, side: &Side<'_>, budget: &mut Budget<'_>) -> &Bag {
        self.bag.get_or_init(|| side.bag(&self.members, budget))
    }
}

pub(super) fn combine(keys: impl IntoIterator<Item = u64>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for key in keys {
        key.hash(&mut hasher);
    }
    hasher.finish()
}

fn can_pair(a: Role, b: Role) -> bool {
    let text = |role| matches!(role, Role::Body | Role::Heading { .. });
    a == b || text(a) && text(b)
}

pub(super) struct Differ<'s, 't, 'b, 'c> {
    pub(super) a: &'s Side<'t>,
    pub(super) b: &'s Side<'t>,
    pub(super) formula: fn(&Cell) -> Option<&str>,
    pub(super) rarity: Rarity,
    pub(super) budget: &'b mut Budget<'c>,
    pub(super) out: Vec<Change>,
    pub(super) left: Leftovers,
}

impl<'s, 't, 'b, 'c> Differ<'s, 't, 'b, 'c> {
    pub(super) fn new(
        a: &'s Side<'t>,
        b: &'s Side<'t>,
        formula: fn(&Cell) -> Option<&str>,
        budget: &'b mut Budget<'c>,
    ) -> Self {
        let filled = |side: &'s Side<'t>| side.bags.iter().filter(|bag| !bag.tokens().is_empty());
        Self {
            a,
            b,
            formula,
            rarity: Rarity::new(filled(a).chain(filled(b))),
            budget,
            out: Vec::new(),
            left: Leftovers::default(),
        }
    }

    pub(super) fn run(mut self) -> Vec<Change> {
        let roots = |side: &Side<'_>, meta: bool| -> Vec<u32> {
            let mut out = Vec::new();
            let mut next = 0;
            while let Some(node) = side.nodes.get(next as usize) {
                if matches!(node.node, NodeRef::Meta(_)) == meta {
                    out.push(next);
                }
                next = node.end;
            }
            out
        };
        self.named(&roots(self.a, true), &roots(self.b, true));
        self.blocks(&roots(self.a, false), &roots(self.b, false));
        self.find_moves()
    }

    /// Meta values with the same key pair.
    fn named(&mut self, a: &[u32], b: &[u32]) {
        let (mut i, mut j) = (0, 0);
        loop {
            let old = a.get(i).copied();
            let new = b.get(j).copied();
            let name = |side: &Side<'_>, index: Option<u32>| {
                index.and_then(|index| side.meta_name(index)).cloned()
            };
            let (old_name, new_name) = (name(self.a, old), name(self.b, new));
            match (old, new) {
                (None, None) => return,
                (Some(old), Some(new)) if old_name == new_name => {
                    self.pair(old, new);
                    (i, j) = (i + 1, j + 1);
                }
                (Some(old), new) if new.is_none() || old_name < new_name => {
                    let part = self.meta_part(self.a, old);
                    self.out.push(deleted(self.a, &part));
                    i += 1;
                }
                (_, Some(new)) => {
                    let part = self.meta_part(self.b, new);
                    self.out.push(inserted(self.b, &part));
                    j += 1;
                }
                (Some(_), None) => return,
            }
        }
    }

    fn meta_part(&self, side: &Side<'_>, index: u32) -> Part {
        Part::new(
            side,
            Unit::Meta,
            side.node(index).role,
            vec![index],
            side.address(index),
        )
    }

    pub(super) fn blocks(&mut self, a: &[u32], b: &[u32]) {
        let parts = |side: &Side<'_>, indices: &[u32]| -> Vec<Part> {
            indices
                .iter()
                .map(|&index| {
                    let role = side.node(index).role;
                    let unit = match (side.node(index).node, role) {
                        (NodeRef::Meta(_), _) => Unit::Meta,
                        (_, Role::Heading { .. }) => Unit::Heading,
                        _ => Unit::Block,
                    };
                    Part::new(side, unit, role, vec![index], side.address(index))
                })
                .collect()
        };
        let (a, b) = (parts(self.a, a), parts(self.b, b));
        self.parts(&a, &b, &mut |this, a, b| {
            if let (&[a], &[b]) = (a.members.as_slice(), b.members.as_slice()) {
                this.pair(a, b);
            }
        });
    }

    /// Aligns two sequences, and calls `changed` for each pair that differs.
    pub(super) fn parts(
        &mut self,
        a: &[Part],
        b: &[Part],
        changed: &mut dyn FnMut(&mut Self, &Part, &Part),
    ) {
        let keys = |parts: &[Part]| parts.iter().map(|part| part.key).collect::<Vec<_>>();
        let (old, new, rarity) = (self.a, self.b, &self.rarity);
        let mut score = |i: usize, j: usize, budget: &mut Budget<'_>| {
            let (a, b) = (a.at(i), b.at(j));
            if !can_pair(a.role, b.role) {
                return 0;
            }
            let percent = rarity.percent(a.bag(old, budget), b.bag(new, budget), budget);
            let same_role = u32::from(a.role == b.role);
            if percent < PAIR_PERCENT {
                0
            } else {
                percent * 2 + same_role
            }
        };
        let pairs = pair_sequences(&keys(a), &keys(b), &mut score, self.budget);
        self.emit(a, b, &pairs, changed);
    }

    pub(super) fn emit(
        &mut self,
        a: &[Part],
        b: &[Part],
        pairs: &[(u32, u32)],
        changed: &mut dyn FnMut(&mut Self, &Part, &Part),
    ) {
        for stretch in stretches(pairs, a.len(), b.len()) {
            match stretch {
                Stretch::Pair(i, j) => {
                    let (a, b) = (a.at(i as usize), b.at(j as usize));
                    if a.key != b.key {
                        changed(self, a, b);
                    }
                }
                Stretch::Gap(ra, rb) => {
                    if ra.len() == 1 && rb.len() == 1 {
                        self.left.swaps.push(self.out.len());
                    }
                    for part in a.at(ra.start as usize..ra.end as usize) {
                        self.left.deleted.push((self.out.len(), part.clone()));
                        self.out.push(deleted(self.a, part));
                    }
                    for part in b.at(rb.start as usize..rb.end as usize) {
                        self.left.inserted.push((self.out.len(), part.clone()));
                        self.out.push(inserted(self.b, part));
                    }
                }
            }
        }
    }

    pub(super) fn pair(&mut self, i: u32, j: u32) {
        if self.a.key(i) == self.b.key(j) {
            return;
        }
        let (old, new) = (self.a.node(i), self.b.node(j));
        let before = self.out.len();
        let (shell_a, shell_b) = (shell(old), shell(new));
        if shell_a != shell_b {
            self.format(i, j, shell_a, shell_b);
        }
        match (old.node, new.node) {
            (NodeRef::Block(Block::Table(a)), NodeRef::Block(Block::Table(b))) => {
                self.table(i, j, a, b);
            }
            (NodeRef::Meta(MetaValue::MetaMap(_)), NodeRef::Meta(MetaValue::MetaMap(_))) => {
                let members = |side: &Side<'_>, index| children(&side.nodes, index).collect();
                let (a, b): (Vec<u32>, Vec<u32>) = (members(self.a, i), members(self.b, j));
                self.named(&a, &b);
            }
            _ if old.is_leaf() && new.is_leaf() => self.leaf(i, j),
            _ if old.is_leaf() || new.is_leaf() => self.replace(i, j),
            _ => self.children(i, j),
        }
        if self.out.len() == before {
            self.format(i, j, shell_and_identifier(old), shell_and_identifier(new));
        }
    }

    fn format(&mut self, i: u32, j: u32, format_a: String, format_b: String) {
        let unit = self.unit(j);
        self.out.push(Change {
            address_a: Some(self.a.address(i)),
            address_b: Some(self.b.address(j)),
            format_a: Some(format_a),
            format_b: Some(format_b),
            ..Change::new(ChangeType::Format, unit)
        });
    }

    fn unit(&self, index: u32) -> Unit {
        let node = self.b.node(index);
        match (node.node, node.role) {
            (NodeRef::Meta(_), _) => Unit::Meta,
            (_, Role::Heading { .. }) => Unit::Heading,
            _ => Unit::Block,
        }
    }

    fn replace(&mut self, i: u32, j: u32) {
        let unit = self.unit(j);
        self.out.push(Change {
            address_a: Some(self.a.address(i)),
            address_b: Some(self.b.address(j)),
            old_text: Some(self.a.text(&[i])),
            new_text: Some(self.b.text(&[j])),
            ..Change::new(ChangeType::Replace, unit)
        });
    }

    fn children(&mut self, i: u32, j: u32) {
        let (old, new) = (self.a.slots(i), self.b.slots(j));
        self.block_slots(&old, &new);
        let items = |side: &Side<'_>, index: u32, slots: Vec<(Slot, Vec<u32>)>| -> Vec<Part> {
            let mut items = vec![Vec::new(); item_count(side.node(index))];
            for (slot, members) in slots {
                let (Slot::Item { item } | Slot::Term { item } | Slot::Definition { item, .. }) =
                    slot
                else {
                    continue;
                };
                if let Some(all) = items.get_mut(item as usize) {
                    all.extend(members);
                }
            }
            let address = side.address(index);
            let part = |(item, members)| {
                let address = address.clone().then(Step::Item(item as u32));
                Part::new(side, Unit::Item, Role::Body, members, address)
            };
            items.into_iter().enumerate().map(part).collect()
        };
        let (a, b) = (items(self.a, i, old), items(self.b, j, new));
        self.parts(&a, &b, &mut |this, a, b| {
            let split = |side: &Side<'_>, part: &Part| -> (Vec<u32>, Vec<u32>) {
                let is_term = |&index: &u32| matches!(side.node(index).slot, Slot::Term { .. });
                part.members.iter().copied().partition(is_term)
            };
            let (old_terms, old_blocks) = split(this.a, a);
            let (new_terms, new_blocks) = split(this.b, b);
            for (&old, &new) in old_terms.iter().zip(&new_terms) {
                this.pair(old, new);
            }
            this.blocks(&old_blocks, &new_blocks);
        });
    }

    pub(super) fn block_slots(&mut self, a: &[(Slot, Vec<u32>)], b: &[(Slot, Vec<u32>)]) {
        for slot in [Slot::Caption, Slot::Blocks] {
            let of = |slots: &[(Slot, Vec<u32>)]| {
                slots
                    .iter()
                    .find(|(found, _)| *found == slot)
                    .map(|(_, members)| members.clone())
                    .unwrap_or_default()
            };
            self.blocks(&of(a), &of(b));
        }
    }

    fn leaf(&mut self, i: u32, j: u32) {
        let (old, new) = (Words::of(self.a.node(i)), Words::of(self.b.node(j)));
        let found = text_diff(&old, &new, self.budget);
        if found.kept_percent < KEPT_PERCENT {
            self.replace(i, j);
        } else {
            let (address_a, address_b) = (self.a.address(i), self.b.address(j));
            for hunk in &found.hunks {
                self.left.texts.push(TextHunk {
                    record: self.out.len(),
                    old: i,
                    new: j,
                    ranges: hunk.clone(),
                });
                let (old_text, new_text) = (old.text(hunk.a.clone()), new.text(hunk.b.clone()));
                let change_type = match (hunk.a.is_empty(), hunk.b.is_empty()) {
                    (true, _) => ChangeType::Insert,
                    (_, true) => ChangeType::Delete,
                    _ => ChangeType::Replace,
                };
                self.out.push(Change {
                    address_a: Some(address_a.clone().with_span(old.span(&hunk.a))),
                    address_b: Some(address_b.clone().with_span(new.span(&hunk.b))),
                    old_text: (!hunk.a.is_empty()).then_some(old_text),
                    new_text: (!hunk.b.is_empty()).then_some(new_text),
                    ..Change::new(change_type, Unit::Text)
                });
            }
            for range in &found.restyled {
                self.out.push(Change {
                    address_a: Some(address_a.clone().with_span(old.span(&range.a))),
                    address_b: Some(address_b.clone().with_span(new.span(&range.b))),
                    old_text: Some(old.text(range.a.clone())),
                    new_text: Some(new.text(range.b.clone())),
                    format_a: Some(old.markup(range.a.start)),
                    format_b: Some(new.markup(range.b.start)),
                    ..Change::new(ChangeType::Format, Unit::Text)
                });
            }
        }
        self.report_new_targets(i, j);
        let notes = |side: &Side<'_>, index: u32| -> Vec<Part> {
            let address = side.address(index);
            let part = |(slot, members)| {
                let Slot::Note { note } = slot else {
                    return None;
                };
                let address = address.clone().then(Step::Note(note));
                Some(Part::new(side, Unit::Block, Role::Body, members, address))
            };
            side.slots(index).into_iter().filter_map(part).collect()
        };
        let (a, b) = (notes(self.a, i), notes(self.b, j));
        self.parts(&a, &b, &mut |this, a, b| {
            this.blocks(&a.members, &b.members);
        });
    }

    fn report_new_targets(&mut self, i: u32, j: u32) {
        let (old, new) = (targets(self.a.node(i)), targets(self.b.node(j)));
        let keys = |targets: &[String]| -> Vec<u64> {
            targets.iter().map(|t| stable_hash(t.as_bytes())).collect()
        };
        let pairs = pair_sequences(&keys(&old), &keys(&new), &mut |_, _, _| 0, self.budget);
        for stretch in stretches(&pairs, old.len(), new.len()) {
            if let Stretch::Gap(a, b) = stretch {
                let old = old.at(a.start as usize..a.end as usize);
                let new = new.at(b.start as usize..b.end as usize);
                for (old, new) in old.iter().zip(new) {
                    self.format(i, j, old.clone(), new.clone());
                }
            }
        }
    }
}

pub(super) fn deleted(side: &Side<'_>, part: &Part) -> Change {
    Change {
        address_a: Some(part.address.clone()),
        old_text: Some(side.text(&part.members)),
        ..Change::new(ChangeType::Delete, part.unit)
    }
}

pub(super) fn inserted(side: &Side<'_>, part: &Part) -> Change {
    Change {
        address_b: Some(part.address.clone()),
        new_text: Some(side.text(&part.members)),
        ..Change::new(ChangeType::Insert, part.unit)
    }
}

fn item_count(node: &TreeNode<'_>) -> usize {
    match node.node {
        NodeRef::Block(Block::BulletList(items)) => items.len(),
        NodeRef::Block(Block::OrderedList(b)) => b.1.len(),
        NodeRef::Block(Block::DefinitionList(items)) => items.len(),
        NodeRef::Meta(MetaValue::MetaList(items)) => items.len(),
        _ => 0,
    }
}

struct Targets(Vec<String>);

impl Visitor for Targets {
    fn inline(&mut self, inline: &Inline) {
        match inline {
            Inline::Link(b) => self.0.push(format!("link {}", b.2.url)),
            Inline::Image(b) => self.0.push(format!("image {}", b.2.url)),
            _ => {}
        }
    }
}

fn targets(node: &TreeNode<'_>) -> Vec<String> {
    let mut found = Targets(Vec::new());
    for inline in node.inlines().unwrap_or(&[]) {
        if !matches!(inline, Inline::Note(_)) {
            query(inline, &mut found);
        }
    }
    found.0
}

/// The kind and the attributes of a node, with no identifier.
fn shell(node: &TreeNode<'_>) -> String {
    let NodeRef::Block(block) = node.node else {
        return String::new();
    };
    let with = |kind: &str, attr: &Attr| {
        let mut out = kind.to_owned();
        for class in &attr.classes {
            out.push_str(" .");
            out.push_str(class);
        }
        for (key, value) in &attr.attributes {
            out.push_str(&format!(" {key}={value}"));
        }
        out
    };
    match block {
        Block::Plain(_) => "plain".to_owned(),
        Block::Para(_) => "paragraph".to_owned(),
        Block::LineBlock(_) => "line_block".to_owned(),
        Block::CodeBlock(b) => with("code", &b.0),
        Block::RawBlock(b) => format!("raw {}", b.0.as_str()),
        Block::BlockQuote(_) => "quote".to_owned(),
        Block::OrderedList(b) => format!(
            "ordered_list {:?} {:?} {:?}",
            b.0.start, b.0.style, b.0.delim
        ),
        Block::BulletList(_) => "bullet_list".to_owned(),
        Block::DefinitionList(_) => "definition_list".to_owned(),
        Block::Header(b) => with(&format!("heading {}", b.0), &b.1),
        Block::HorizontalRule => "rule".to_owned(),
        Block::Table(table) => with("table", &table.attr),
        Block::Figure(b) => with("figure", &b.0),
        Block::Div(b) => with("div", &b.0),
    }
}

fn shell_and_identifier(node: &TreeNode<'_>) -> String {
    let id = |attr: &Attr| (!attr.id.is_empty()).then(|| format!(" #{}", attr.id));
    let id = match node.node {
        NodeRef::Block(Block::Header(b)) => id(&b.1),
        NodeRef::Block(Block::CodeBlock(b)) => id(&b.0),
        NodeRef::Block(Block::Div(b)) => id(&b.0),
        NodeRef::Block(Block::Figure(b)) => id(&b.0),
        NodeRef::Block(Block::Table(table)) => Some(table_details(table)),
        _ => None,
    };
    shell(node) + id.as_deref().unwrap_or("")
}

pub(super) fn table_details(table: &Table) -> String {
    let columns: Vec<String> = table
        .col_specs
        .iter()
        .map(|spec| format!("{:?}", spec.align))
        .collect();
    format!(" #{} {}", table.attr.id, columns.join(" "))
}
