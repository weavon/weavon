//! Reference-counted copy-on-write document tree for `weavon-lua`.
//!
//! Converting between `weavon_ast` and this shared representation once at the
//! boundary of a Lua filter lets every push to Lua, unmodified return from Lua,
//! `:clone()`, depth check, and DAG-expansion check run in `O(1)` time per
//! node instead of deep-cloning subtrees at every level (I-LUA-11).
//!
//! Each object of the `pandoc` module is one [`Node`]: a [`Kind`] and its
//! fields. The table in `tree/kind.rs` names the fields, so one function reads,
//! sets, measures or walks a field of all types.
//!
//! Every heap allocation inside this tree is accounted against
//! [`RuntimeLimits::max_memory`](crate::RuntimeLimits::max_memory) via
//! [`AstMemory`] and released on `Drop` when Lua collects unreachable userdata
//! (I-LUA-07).

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;

use mlua::{Lua, Value, WeakLua};
use weavon_ast::{ColSpec, Format, OrderedMap, Text};

use crate::peek::{Cx, Peek, PeekError};
use crate::runtime::RuntimeLimits;

mod ast;
mod kind;
mod work;

pub(crate) use ast::{
    block_from_ast, blocks_from_ast, inline_from_ast, inlines_from_ast, meta_from_ast,
    pandoc_from_ast, to_ast,
};
pub(crate) use kind::{Constructor, Kind, Spec};
pub(crate) use work::write_work_estimate;

/// The size and the depth of a subtree, or of a list of subtrees.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    /// Number of list nesting levels strictly below a node, matching
    /// `walk::check_list`. A leaf (`Str`, `Space`, `HorizontalRule`) has `0`;
    /// an empty container (`Div {}`) has `0`; `Emph { Str "a" }` has `1`.
    pub(crate) height: u32,
    /// Logical expanded node count (saturating sum).
    pub(crate) nodes: usize,
    /// Logical expanded string byte count (saturating sum).
    pub(crate) bytes: usize,
}

impl Stats {
    pub(crate) fn add(&mut self, other: Self) {
        self.height = self.height.max(other.height);
        self.nodes = self.nodes.saturating_add(other.nodes);
        self.bytes = self.bytes.saturating_add(other.bytes);
    }

    /// An estimate that grows with the nodes and the bytes.
    pub(crate) fn weigh(self, per_node: usize, per_byte: usize) -> usize {
        (self.nodes.saturating_mul(per_node)).saturating_add(self.bytes.saturating_mul(per_byte))
    }
}

struct Tracker {
    used: Cell<usize>,
    #[cfg(test)]
    total_allocated: Cell<usize>,
    limit: Option<(usize, WeakLua)>,
}

/// Live Rust AST heap byte tracker attached to one Lua state (I-LUA-07).
#[derive(Clone)]
pub(crate) struct AstMemory(Rc<Tracker>);

impl AstMemory {
    pub(crate) fn new(lua: &Lua, limit: Option<usize>) -> Self {
        Self(Rc::new(Tracker {
            used: Cell::new(0),
            #[cfg(test)]
            total_allocated: Cell::new(0),
            limit: limit.map(|limit| (limit, lua.weak())),
        }))
    }

    /// The memory limit of the Lua state.
    pub(crate) fn limit(&self) -> Option<usize> {
        self.0.limit.as_ref().map(|(limit, _)| *limit)
    }

    /// The bytes that live nodes use now.
    pub(crate) fn used(&self) -> usize {
        self.0.used.get()
    }

    /// Gives the Lua heap the part of `max_memory` that host allocations do not
    /// use, so that the Lua heap and the host together stay inside `max_memory`.
    /// The Lua allocator of `mlua` refuses an allocation above this limit.
    fn set_used(&self, lua: Option<&Lua>, used: usize) {
        self.0.used.set(used);
        if let (Some(limit), Some(lua)) = (self.limit(), lua) {
            // A limit of 0 means "no limit" in `mlua`. The smallest limit is 1.
            let _ = lua.set_memory_limit(limit.saturating_sub(used).max(1));
        }
    }

    #[cfg(test)]
    pub(crate) fn total_allocated_bytes(&self) -> usize {
        self.0.total_allocated.get()
    }
}

/// Drop guard decrementing [`AstMemory::used`] when a shared node is freed.
pub(crate) struct AstAlloc {
    memory: AstMemory,
    bytes: usize,
}

impl AstAlloc {
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
}

impl std::fmt::Debug for AstAlloc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.bytes.fmt(f)
    }
}

impl Drop for AstAlloc {
    fn drop(&mut self) {
        let used = self.memory.used().saturating_sub(self.bytes);
        let lua = (self.memory.0.limit.as_ref()).and_then(|(_, lua)| lua.try_upgrade());
        self.memory.set_used(lua.as_ref(), used);
    }
}

fn memory_tracker(lua: &Lua) -> AstMemory {
    if let Some(mem) = lua.app_data_ref::<AstMemory>() {
        return AstMemory::clone(&mem);
    }
    let limit = lua
        .app_data_ref::<RuntimeLimits>()
        .and_then(|limits| limits.max_memory);
    let mem = AstMemory::new(lua, limit);
    lua.set_app_data(mem.clone());
    mem
}

/// Checks that `lua.used_memory() + host_used + extra_bytes` fits inside
/// `max_memory`, collecting Lua garbage twice before failing with Lua's
/// standard `"not enough memory"`.
pub(crate) fn check_can_alloc_lua(lua: &Lua, extra_bytes: usize) -> Peek<()> {
    check_can_alloc(lua, &memory_tracker(lua), extra_bytes)
}

pub(crate) fn check_materialize_ast(lua: &Lua, stats: Stats) -> Peek<()> {
    check_can_alloc_lua(lua, stats.weigh(48, 2))?;
    crate::runtime::charge_host_work(lua, stats.weigh(16, 1).max(1) as u64)
}

fn check_can_alloc(lua: &Lua, memory: &AstMemory, extra_bytes: usize) -> Peek<()> {
    let Some(limit) = memory.limit() else {
        return Ok(());
    };
    let exceeds = || {
        lua.used_memory()
            .saturating_add(memory.used())
            .saturating_add(extra_bytes)
            > limit
    };
    if exceeds() {
        let _ = lua.gc_collect();
        let _ = lua.gc_collect();
        if exceeds() {
            let penalty = extra_bytes.clamp(100_000, 10_000_000) as u64;
            crate::runtime::charge_host_work(lua, penalty)?;
            return Err(PeekError::memory("not enough memory".into()));
        }
    }
    Ok(())
}

/// Returns the remaining bytes available under `max_memory` (Lua + host), or
/// `None` when no memory limit is set.
pub(crate) fn remaining_memory(lua: &Lua) -> Option<usize> {
    let memory = memory_tracker(lua);
    let limit = memory.limit()?;
    Some(limit.saturating_sub(lua.used_memory().saturating_add(memory.used())))
}

/// Accounts `bytes` of new Rust AST/host heap allocation against `max_memory`.
/// Triggers Lua GC twice before failing with Lua's standard `"not enough memory"`.
pub(crate) fn alloc_lua(lua: &Lua, bytes: usize) -> Peek<AstAlloc> {
    let memory = memory_tracker(lua);
    check_can_alloc(lua, &memory, bytes)?;
    memory.set_used(Some(lua), memory.used().saturating_add(bytes));
    #[cfg(test)]
    memory
        .0
        .total_allocated
        .set(memory.total_allocated_bytes().saturating_add(bytes));
    Ok(AstAlloc { memory, bytes })
}

struct Kept(AstAlloc);

pub(crate) fn keep_lua(lua: &Lua, bytes: usize) -> Peek<()> {
    let mut alloc = alloc_lua(lua, bytes)?;
    if let Some(mut kept) = lua.app_data_mut::<Kept>() {
        kept.0.bytes = kept
            .0
            .bytes
            .saturating_add(std::mem::take(&mut alloc.bytes));
        return Ok(());
    }
    lua.set_app_data(Kept(alloc));
    Ok(())
}

/// The metadata of a document, or a map inside of it.
pub(crate) type Map = OrderedMap<Field>;

/// One item of a definition list: the term and its definitions.
pub(crate) type Definition = (Vec<Node>, Vec<Vec<Node>>);

/// A value of a node, or a metadata value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Field {
    /// No short caption.
    Nil,
    Bool(bool),
    Int(i64),
    Constructor(Constructor),
    Text(Text),
    Format(Format),
    /// `None` is the empty attribute set, which most elements have.
    Attr(Option<Node>),
    Node(Node),
    /// Table bodies, rows, cells or citations.
    Nodes(Vec<Node>),
    Inlines(Vec<Node>),
    Blocks(Vec<Node>),
    /// The lines of a line block.
    Lines(Vec<Vec<Node>>),
    /// The items of a bullet list or an ordered list.
    Items(Vec<Vec<Node>>),
    Definitions(Vec<Definition>),
    Texts(Vec<Text>),
    Pairs(Vec<(Text, Text)>),
    ColSpecs(Vec<ColSpec>),
    /// The parts of a version.
    Parts(Vec<i64>),
    /// A list of metadata values.
    List(Vec<Field>),
    /// A map of metadata values.
    Map(Box<Map>),
    /// The metadata of a document.
    Meta(Box<Map>),
}

/// The fields of a new node. The type of the node tells how many are in use.
pub(crate) type Fields = [Field; 6];

pub(crate) const NO_FIELDS: Fields = [const { Field::Nil }; 6];

/// The type of a list of elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum List {
    Inlines,
    Blocks,
}

impl List {
    pub(crate) fn name(self) -> &'static str {
        match self {
            List::Inlines => "Inlines",
            List::Blocks => "Blocks",
        }
    }

    /// The list with this name. Each other name means `Blocks`.
    pub(crate) fn from_name(name: &str) -> Self {
        if name == "Inlines" {
            List::Inlines
        } else {
            List::Blocks
        }
    }

    pub(crate) fn peek(self, cx: &Cx, value: &Value) -> Peek<Vec<Node>> {
        match self {
            List::Inlines => cx.sinlines_fuzzy(value),
            List::Blocks => cx.sblocks_fuzzy(value),
        }
    }
}

/// The statistics of a list. Its height is `0` when it is empty, and else one
/// more than the largest height of an item.
pub(crate) fn list_stats(items: &[Node]) -> Stats {
    let mut stats = Stats::default();
    for item in items {
        stats.add(item.stats());
    }
    if !items.is_empty() {
        stats.height = stats.height.saturating_add(1);
    }
    stats
}

/// Heap bytes occupied by a `Text` (`CompactString`: inline up to 24 bytes,
/// heap-allocated buffer plus header and allocator overhead above 24 bytes).
fn text_heap_bytes(text: &Text) -> usize {
    if text.len() > 24 {
        text.len().saturating_add(80)
    } else {
        0
    }
}

/// Adds up the statistics and the heap bytes of the fields of one node. The
/// heap bytes do not include the child nodes, which have their own account.
#[derive(Default)]
struct Meter {
    stats: Stats,
    heap: usize,
}

impl Meter {
    fn count(&mut self, nodes: usize) {
        self.stats.nodes = self.stats.nodes.saturating_add(nodes);
    }

    fn room<T>(&mut self, items: &Vec<T>) {
        let bytes = items.capacity().saturating_mul(size_of::<T>());
        self.heap = self.heap.saturating_add(bytes);
    }

    fn text(&mut self, text: &Text) {
        self.count(1);
        self.stats.bytes = self.stats.bytes.saturating_add(text.len());
        self.heap = self.heap.saturating_add(text_heap_bytes(text));
    }

    fn list(&mut self, items: &Vec<Node>) {
        self.stats.add(list_stats(items));
        self.room(items);
    }

    fn lists(&mut self, lists: &Vec<Vec<Node>>) {
        self.count(lists.len());
        self.room(lists);
        for list in lists {
            self.list(list);
        }
    }

    fn field(&mut self, field: &Field) {
        match field {
            Field::Nil | Field::Bool(_) | Field::Int(_) | Field::Constructor(_) => {}
            Field::Text(text) | Field::Format(Format(text)) => self.text(text),
            Field::Attr(None) => self.count(1),
            Field::Attr(Some(node)) | Field::Node(node) => self.stats.add(node.stats()),
            Field::Nodes(nodes) => {
                self.room(nodes);
                for node in nodes {
                    self.stats.add(node.stats());
                }
            }
            Field::Inlines(items) | Field::Blocks(items) => self.list(items),
            Field::Lines(lists) | Field::Items(lists) => self.lists(lists),
            Field::Definitions(items) => {
                self.count(items.len());
                self.room(items);
                for (term, definitions) in items {
                    self.list(term);
                    self.lists(definitions);
                }
            }
            Field::Texts(texts) => {
                self.room(texts);
                for text in texts {
                    self.text(text);
                }
            }
            Field::Pairs(pairs) => {
                self.room(pairs);
                for (key, value) in pairs {
                    self.text(key);
                    self.text(value);
                }
            }
            Field::ColSpecs(specs) => {
                self.count(specs.len());
                self.room(specs);
            }
            Field::Parts(parts) => {
                self.count(parts.len());
                self.room(parts);
            }
            Field::List(values) => {
                self.room(values);
                for value in values {
                    self.value(value);
                }
            }
            Field::Map(map) | Field::Meta(map) => {
                for (key, value) in map.iter() {
                    self.text(key);
                    self.heap = self.heap.saturating_add(size_of::<(Text, Field)>());
                    self.value(value);
                }
            }
        }
    }

    /// Adds a metadata value, which is a node one level below its parent.
    fn value(&mut self, value: &Field) {
        let mut meter = Meter::default();
        meter.count(1);
        meter.field(value);
        let nested = matches!(value, Field::List(_) | Field::Map(_));
        let height = meter.stats.height;
        meter.stats.height = height.saturating_add(u32::from(nested)).max(1);
        self.stats.add(meter.stats);
        self.heap = self.heap.saturating_add(meter.heap);
    }
}

/// The statistics of a metadata value.
pub(crate) fn value_stats(value: &Field) -> Stats {
    let mut meter = Meter::default();
    match value {
        Field::Meta(_) => meter.field(value),
        value => meter.value(value),
    }
    meter.stats
}

/// Per-`Rc` allocation overhead: 16-byte `RcBox` counts plus allocator bucket
/// rounding and magazine fragmentation on small heap blocks.
const RC_OVERHEAD: usize = 96;

#[derive(Debug)]
struct Inner<F: ?Sized> {
    kind: Kind,
    stats: Stats,
    _alloc: AstAlloc,
    fields: F,
}

/// An object of the `pandoc` module: an element, or a part of one.
#[derive(Debug, Clone)]
pub(crate) struct Node(Rc<Inner<[Field]>>);

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.ptr_eq(other) || (self.kind() == other.kind() && self.fields() == other.fields())
    }
}

#[inline(never)]
fn admit(
    lua: &Lua,
    limits: Option<&Cx>,
    kind: Kind,
    fields: &[Field],
    size: usize,
) -> Peek<(Stats, AstAlloc)> {
    let mut meter = Meter::default();
    meter.count(usize::from(kind <= Kind::Row));
    for field in fields {
        meter.field(field);
    }
    if let Some(cx) = limits {
        cx.check_stats(meter.stats)?;
    }
    let heap = RC_OVERHEAD.saturating_add(size).saturating_add(meter.heap);
    Ok((meter.stats, alloc_lua(lua, heap)?))
}

impl Node {
    #[inline(never)]
    fn make<const N: usize>(
        lua: &Lua,
        limits: Option<&Cx>,
        kind: Kind,
        fields: [Field; N],
    ) -> Peek<Self> {
        let (stats, alloc) = admit(lua, limits, kind, &fields, size_of::<Inner<[Field; N]>>())?;
        Ok(Self(Rc::new(Inner {
            kind,
            stats,
            _alloc: alloc,
            fields,
        })))
    }

    /// Makes a node from values that already passed the document limits.
    pub(crate) fn trusted<const N: usize>(lua: &Lua, kind: Kind, fields: [Field; N]) -> Peek<Self> {
        Self::make(lua, None, kind, fields)
    }

    /// Makes a node from values of a script, which the document limits bound.
    pub(crate) fn new<const N: usize>(cx: &Cx, kind: Kind, fields: [Field; N]) -> Peek<Self> {
        Self::make(cx.lua, Some(cx), kind, fields)
    }

    /// As [`Node::new`], with the fields of a type that is not known here.
    pub(crate) fn from_fields(cx: &Cx, kind: Kind, fields: Fields) -> Peek<Self> {
        fn first<const N: usize>(fields: Fields) -> [Field; N] {
            let mut fields = fields.into_iter();
            std::array::from_fn(|_| fields.next().unwrap_or(Field::Nil))
        }
        macro_rules! sized {
            ($($len:literal)*) => {
                match kind.field_count() {
                    $($len => Self::new(cx, kind, first::<$len>(fields)),)*
                    _ => Self::new(cx, kind, []),
                }
            };
        }
        sized!(1 2 3 4 5 6)
    }

    /// Clones of the fields, for a changed copy of this node.
    pub(crate) fn clone_fields(&self) -> Fields {
        let mut fields = NO_FIELDS;
        for (slot, field) in fields.iter_mut().zip(self.fields()) {
            *slot = field.clone();
        }
        fields
    }

    /// A copy with a new value of the field at `index`.
    pub(crate) fn with_field(&self, cx: &Cx, index: usize, field: Field) -> Peek<Self> {
        let mut fields = self.clone_fields();
        if let Some(slot) = fields.get_mut(index) {
            *slot = field;
        }
        Self::from_fields(cx, self.kind(), fields)
    }

    pub(crate) fn kind(&self) -> Kind {
        self.0.kind
    }

    pub(crate) fn type_name(&self) -> &'static str {
        self.kind().type_name()
    }

    pub(crate) fn fields(&self) -> &[Field] {
        &self.0.fields
    }

    pub(crate) fn stats(&self) -> Stats {
        self.0.stats
    }

    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn ptr_id(&self) -> usize {
        Rc::as_ptr(&self.0).addr()
    }

    /// The inlines, blocks or nodes of the field at `index`.
    pub(crate) fn list(&self, index: usize) -> &[Node] {
        match self.fields().get(index) {
            Some(Field::Inlines(items) | Field::Blocks(items) | Field::Nodes(items)) => items,
            _ => &[],
        }
    }

    /// The key-value pairs of an `AttributeList`.
    pub(crate) fn pairs(&self) -> Option<&[(Text, Text)]> {
        match self.fields() {
            [Field::Pairs(pairs)] => Some(pairs),
            _ => None,
        }
    }

    /// The parts of a `Version`.
    pub(crate) fn parts(&self) -> Option<&[i64]> {
        match self.fields() {
            [Field::Parts(parts)] => Some(parts),
            _ => None,
        }
    }

    /// The metadata of a `Pandoc` object.
    pub(crate) fn meta(&self) -> Option<&Map> {
        match self.fields() {
            [_, Field::Meta(meta)] => Some(meta),
            _ => None,
        }
    }

    /// The field that holds this attribute set.
    pub(crate) fn into_attr_field(self) -> Field {
        let empty = self.stats().nodes == 1 && self.stats().bytes == 0;
        Field::Attr((!empty).then_some(self))
    }
}
