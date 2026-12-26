//! Reference-counted copy-on-write document tree for `weavon-lua`.
//!
//! Converting between `weavon_ast` and this shared representation once at the
//! boundary of a Lua filter lets every push to Lua, unmodified return from Lua,
//! `:clone()`, depth check, and DAG-expansion check run in `O(1)` time per
//! node instead of deep-cloning subtrees at every level (I-LUA-11).
//!
//! Every heap allocation inside this tree is accounted against
//! [`RuntimeLimits::max_memory`](crate::RuntimeLimits::max_memory) via
//! [`AstMemory`] and released on `Drop` when Lua collects unreachable userdata
//! (I-LUA-07).

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;

use mlua::{Lua, WeakLua};
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell as AstCell, Citation, CitationMode, ColSpec, Format,
    Inline, ListAttributes, MathType, Meta, MetaValue, OrderedMap, Pandoc, QuoteType, Row, Table,
    TableBody, TableFoot, TableHead, Target, Text,
};

use crate::peek::{Cx, Peek, PeekError};
use crate::runtime::RuntimeLimits;

mod block;
mod inline;
mod table;

pub(crate) use block::{SBlock, SBlockKind, STable, blocks_from_ast, blocks_to_ast};
pub(crate) use inline::{
    SCitation, SCitationData, SInline, SInlineKind, inlines_from_ast, inlines_to_ast,
};
pub(crate) use table::{
    SCaption, SCaptionData, SCell, SCellData, SRow, SRowData, STableBody, STableBodyData,
    STableSection, STableSectionData,
};

/// Cached structural statistics stored on every shared AST node.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    /// Number of list nesting levels strictly below this node, matching
    /// `walk::check_list`. A leaf (`Str`, `Space`, `HorizontalRule`) has `0`;
    /// an empty container (`Div {}`) has `0`; `Emph { Str "a" }` has `1`.
    pub(crate) child_height: u32,
    /// Logical expanded node count of this subtree (saturating sum).
    pub(crate) expanded_nodes: usize,
    /// Logical expanded string byte count of this subtree (saturating sum).
    pub(crate) expanded_bytes: usize,
}

/// Summary statistics of a slice of child nodes (`Vec<SInline>` or `Vec<SBlock>`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ListStats {
    /// Nesting height of the list itself (`0` when empty, else `1 + max(child_height)`).
    pub(crate) list_height: u32,
    /// Sum of logical expanded node counts of the list elements.
    pub(crate) expanded_nodes: usize,
    /// Sum of logical expanded string byte counts of the list elements.
    pub(crate) expanded_bytes: usize,
}

impl ListStats {
    pub(crate) fn combine(self, other: Self) -> Self {
        Self {
            list_height: self.list_height.max(other.list_height),
            expanded_nodes: self.expanded_nodes.saturating_add(other.expanded_nodes),
            expanded_bytes: self.expanded_bytes.saturating_add(other.expanded_bytes),
        }
    }
}

/// Live Rust AST heap byte tracker attached to one Lua state (I-LUA-07).
#[derive(Clone)]
pub(crate) struct AstMemory {
    used: Rc<Cell<usize>>,
    #[cfg(test)]
    total_allocated: Rc<Cell<usize>>,
    limit: Option<usize>,
}

impl AstMemory {
    pub(crate) fn new(limit: Option<usize>) -> Self {
        Self {
            used: Rc::new(Cell::new(0)),
            #[cfg(test)]
            total_allocated: Rc::new(Cell::new(0)),
            limit,
        }
    }

    pub(crate) fn used_rc(&self) -> Rc<Cell<usize>> {
        Rc::clone(&self.used)
    }

    #[cfg(test)]
    pub(crate) fn total_allocated_bytes(&self) -> usize {
        self.total_allocated.get()
    }
}

/// Drop guard decrementing [`AstMemory::used`] when a shared node is freed.
pub(crate) struct AstAlloc {
    used: Rc<Cell<usize>>,
    bytes: usize,
    limit: Option<(usize, WeakLua)>,
}

impl AstAlloc {
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
}

impl std::fmt::Debug for AstAlloc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AstAlloc")
            .field("bytes", &self.bytes)
            .finish()
    }
}

impl Drop for AstAlloc {
    fn drop(&mut self) {
        self.used.set(self.used.get().saturating_sub(self.bytes));
        if let Some((limit, lua)) = &self.limit
            && let Some(lua) = lua.try_upgrade()
        {
            sync_lua_heap_limit(&lua, *limit, self.used.get());
        }
    }
}

/// Gives the Lua heap the part of `max_memory` that host allocations do not
/// use, so that the Lua heap and the host together stay inside `max_memory`.
/// The Lua allocator of `mlua` refuses an allocation above this limit.
fn sync_lua_heap_limit(lua: &Lua, limit: usize, host_used: usize) {
    // A limit of 0 means "no limit" in `mlua`. The smallest limit is 1.
    let _ = lua.set_memory_limit(limit.saturating_sub(host_used).max(1));
}

fn memory_tracker(lua: &Lua) -> AstMemory {
    if let Some(mem) = lua.app_data_ref::<AstMemory>() {
        return AstMemory::clone(&mem);
    }
    let limit = lua
        .app_data_ref::<RuntimeLimits>()
        .and_then(|limits| limits.max_memory);
    let mem = AstMemory::new(limit);
    lua.set_app_data(mem.clone());
    mem
}

/// Checks that `lua.used_memory() + host_used + extra_bytes` fits inside
/// `max_memory`, collecting Lua garbage twice before failing with Lua's
/// standard `"not enough memory"`.
pub(crate) fn check_can_alloc_lua(lua: &Lua, extra_bytes: usize) -> Peek<()> {
    check_can_alloc(lua, &memory_tracker(lua), extra_bytes)
}

fn check_can_alloc(lua: &Lua, tracker: &AstMemory, extra_bytes: usize) -> Peek<()> {
    if let Some(limit) = tracker.limit {
        let exceeds = |used: usize| {
            lua.used_memory()
                .saturating_add(used)
                .saturating_add(extra_bytes)
                > limit
        };
        if exceeds(tracker.used.get()) {
            let _ = lua.gc_collect();
            let _ = lua.gc_collect();
            if exceeds(tracker.used.get()) {
                let penalty = extra_bytes.clamp(100_000, 10_000_000) as u64;
                crate::runtime::charge_host_work(lua, penalty)?;
                return Err(PeekError::memory("not enough memory".into()));
            }
        }
    }
    Ok(())
}

/// Returns the remaining bytes available under `max_memory` (Lua + host), or
/// `None` when no memory limit is set.
pub(crate) fn remaining_memory(lua: &Lua) -> Option<usize> {
    let tracker = memory_tracker(lua);
    let limit = tracker.limit?;
    Some(limit.saturating_sub(lua.used_memory().saturating_add(tracker.used.get())))
}

/// Accounts `bytes` of new Rust AST/host heap allocation against `max_memory`.
/// Triggers Lua GC twice before failing with Lua's standard `"not enough memory"`.
pub(crate) fn alloc_lua(lua: &Lua, bytes: usize) -> Peek<Option<AstAlloc>> {
    let tracker = memory_tracker(lua);
    check_can_alloc(lua, &tracker, bytes)?;
    tracker.used.set(tracker.used.get().saturating_add(bytes));
    let limit = tracker.limit.map(|limit| (limit, lua.weak()));
    if let Some((limit, _)) = &limit {
        sync_lua_heap_limit(lua, *limit, tracker.used.get());
    }
    #[cfg(test)]
    tracker
        .total_allocated
        .set(tracker.total_allocated.get().saturating_add(bytes));
    Ok(Some(AstAlloc {
        used: tracker.used,
        bytes,
        limit,
    }))
}

struct Kept(AstAlloc);

pub(crate) fn keep_lua(lua: &Lua, bytes: usize) -> Peek<()> {
    let Some(mut alloc) = alloc_lua(lua, bytes)? else {
        return Ok(());
    };
    let added = lua.app_data_mut::<Kept>().map(|mut kept| {
        kept.0.bytes = kept
            .0
            .bytes
            .saturating_add(std::mem::take(&mut alloc.bytes));
    });
    if added.is_none() {
        lua.set_app_data(Kept(alloc));
    }
    Ok(())
}

/// Per-`Rc` allocation overhead: 16-byte `RcBox` counts plus allocator bucket
/// rounding and magazine fragmentation on small heap blocks.
const RC_OVERHEAD: usize = 96;

/// Heap bytes occupied by a `Text` (`CompactString`: inline up to 24 bytes,
/// heap-allocated buffer plus header and allocator overhead above 24 bytes).
fn text_heap_bytes(text: &Text) -> usize {
    if text.len() > 24 {
        text.len().saturating_add(80)
    } else {
        0
    }
}

fn attr_counts(attr: &Attr) -> (usize, usize) {
    let mut nodes = 1usize + attr.classes.len() + attr.attributes.len().saturating_mul(2);
    let mut bytes = attr.id.len();
    for class in &attr.classes {
        bytes = bytes.saturating_add(class.len());
    }
    for (k, v) in &attr.attributes {
        bytes = bytes.saturating_add(k.len()).saturating_add(v.len());
    }
    if nodes == 0 {
        nodes = 1;
    }
    (nodes, bytes)
}

fn attr_heap_bytes(attr: &Attr) -> usize {
    let mut text_bytes = text_heap_bytes(&attr.id);
    for class in &attr.classes {
        text_bytes = text_bytes.saturating_add(text_heap_bytes(class));
    }
    for (k, v) in &attr.attributes {
        text_bytes = text_bytes
            .saturating_add(text_heap_bytes(k))
            .saturating_add(text_heap_bytes(v));
    }
    size_of::<Attr>()
        .saturating_add(text_bytes)
        .saturating_add(attr.classes.capacity().saturating_mul(size_of::<Text>()))
        .saturating_add(
            attr.attributes
                .capacity()
                .saturating_mul(size_of::<(Text, Text)>()),
        )
}

pub(crate) fn inlines_stats(items: &[SInline]) -> ListStats {
    if items.is_empty() {
        return ListStats::default();
    }
    let mut max_child = 0u32;
    let mut nodes = 0usize;
    let mut bytes = 0usize;
    for item in items {
        let s = item.stats();
        max_child = max_child.max(s.child_height);
        nodes = nodes.saturating_add(s.expanded_nodes);
        bytes = bytes.saturating_add(s.expanded_bytes);
    }
    ListStats {
        list_height: max_child.saturating_add(1),
        expanded_nodes: nodes,
        expanded_bytes: bytes,
    }
}

pub(crate) fn blocks_stats(items: &[SBlock]) -> ListStats {
    if items.is_empty() {
        return ListStats::default();
    }
    let mut max_child = 0u32;
    let mut nodes = 0usize;
    let mut bytes = 0usize;
    for item in items {
        let s = item.stats();
        max_child = max_child.max(s.child_height);
        nodes = nodes.saturating_add(s.expanded_nodes);
        bytes = bytes.saturating_add(s.expanded_bytes);
    }
    ListStats {
        list_height: max_child.saturating_add(1),
        expanded_nodes: nodes,
        expanded_bytes: bytes,
    }
}

pub(crate) trait Measure {
    /// Returns the statistics of the subtree, and the heap bytes of this node
    /// without its children.
    fn measure(&self) -> (Stats, usize);
}

#[derive(Debug)]
struct SharedInner<T> {
    data: T,
    stats: Stats,
    _alloc: Option<AstAlloc>,
}

#[derive(Debug)]
pub(crate) struct Shared<T>(Rc<SharedInner<T>>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        self.ptr_eq(other) || self.data() == other.data()
    }
}

impl<T> Shared<T> {
    pub(crate) fn data(&self) -> &T {
        &self.0.data
    }

    pub(crate) fn stats(&self) -> Stats {
        self.0.stats
    }

    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn ptr_id(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
}

impl<T: Measure> Shared<T> {
    /// Makes a node from a value that already passed the document limits.
    pub(crate) fn new_lua(lua: &Lua, data: T) -> Peek<Self> {
        Self::make(lua, None, data)
    }

    /// Makes a node from a value of a script, which the document limits bound.
    pub(crate) fn new(cx: &Cx, data: T) -> Peek<Self> {
        Self::make(cx.lua, Some(cx), data)
    }

    #[inline(never)]
    fn make(lua: &Lua, limits: Option<&Cx>, data: T) -> Peek<Self> {
        let (stats, heap) = data.measure();
        if let Some(cx) = limits {
            cx.check_stats(stats)?;
        }
        let alloc = alloc_lua(lua, heap)?;
        Ok(Self(Rc::new(SharedInner {
            data,
            stats,
            _alloc: alloc,
        })))
    }
}

/// Reference-counted wrapper for leaf/small tracked values (`Attr`, `AttributeList`, `Version`).
#[derive(Debug)]
struct TrackedInner<T> {
    value: T,
    _alloc: Option<AstAlloc>,
}

#[derive(Debug, Clone)]
pub(crate) struct SAttr(Rc<TrackedInner<Attr>>);

impl PartialEq for SAttr {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.value == other.0.value
    }
}

impl SAttr {
    pub(crate) fn new_lua(lua: &Lua, attr: Attr) -> Peek<Self> {
        let bytes = RC_OVERHEAD
            .saturating_add(size_of::<TrackedInner<Attr>>())
            .saturating_add(attr_heap_bytes(&attr));
        let alloc = alloc_lua(lua, bytes)?;
        Ok(Self(Rc::new(TrackedInner {
            value: attr,
            _alloc: alloc,
        })))
    }

    pub(crate) fn new(cx: &Cx, attr: Attr) -> Peek<Self> {
        let (nodes, bytes) = attr_counts(&attr);
        cx.check_stats(Stats {
            child_height: 0,
            expanded_nodes: nodes,
            expanded_bytes: bytes,
        })?;
        let heap = RC_OVERHEAD
            .saturating_add(size_of::<TrackedInner<Attr>>())
            .saturating_add(attr_heap_bytes(&attr));
        let alloc = alloc_lua(cx.lua, heap)?;
        Ok(Self(Rc::new(TrackedInner {
            value: attr,
            _alloc: alloc,
        })))
    }

    pub(crate) fn get(&self) -> &Attr {
        &self.0.value
    }

    pub(crate) fn into_attr(self) -> Attr {
        match Rc::try_unwrap(self.0) {
            Ok(inner) => inner.value,
            Err(shared) => shared.value.clone(),
        }
    }

    pub(crate) fn stats(&self) -> Stats {
        let (expanded_nodes, expanded_bytes) = attr_counts(&self.0.value);
        Stats {
            child_height: 0,
            expanded_nodes,
            expanded_bytes,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SAttributeList(Rc<TrackedInner<Vec<(Text, Text)>>>);

impl PartialEq for SAttributeList {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.value == other.0.value
    }
}

impl SAttributeList {
    pub(crate) fn new_lua(lua: &Lua, pairs: Vec<(Text, Text)>) -> Peek<Self> {
        let text_bytes: usize = pairs
            .iter()
            .map(|(k, v)| k.len().saturating_add(v.len()))
            .sum();
        let heap = size_of::<TrackedInner<Vec<(Text, Text)>>>()
            .saturating_add(text_bytes)
            .saturating_add(pairs.capacity().saturating_mul(size_of::<(Text, Text)>()));
        let alloc = alloc_lua(lua, heap)?;
        Ok(Self(Rc::new(TrackedInner {
            value: pairs,
            _alloc: alloc,
        })))
    }

    pub(crate) fn new(cx: &Cx, pairs: Vec<(Text, Text)>) -> Peek<Self> {
        let text_bytes: usize = pairs
            .iter()
            .map(|(k, v)| k.len().saturating_add(v.len()))
            .sum();
        cx.check_stats(Stats {
            child_height: 0,
            expanded_nodes: pairs.len().saturating_mul(2),
            expanded_bytes: text_bytes,
        })?;
        let heap = size_of::<TrackedInner<Vec<(Text, Text)>>>()
            .saturating_add(text_bytes)
            .saturating_add(pairs.capacity().saturating_mul(size_of::<(Text, Text)>()));
        let alloc = alloc_lua(cx.lua, heap)?;
        Ok(Self(Rc::new(TrackedInner {
            value: pairs,
            _alloc: alloc,
        })))
    }

    pub(crate) fn get(&self) -> &[(Text, Text)] {
        &self.0.value
    }

    pub(crate) fn stats(&self) -> Stats {
        let text_bytes: usize = self
            .0
            .value
            .iter()
            .map(|(k, v)| k.len().saturating_add(v.len()))
            .sum();
        Stats {
            child_height: 0,
            expanded_nodes: self.0.value.len().saturating_mul(2),
            expanded_bytes: text_bytes,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SVersion(Rc<TrackedInner<Vec<i64>>>);

impl PartialEq for SVersion {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.value == other.0.value
    }
}

impl SVersion {
    pub(crate) fn new_lua(lua: &Lua, parts: Vec<i64>) -> Peek<Self> {
        let heap = size_of::<TrackedInner<Vec<i64>>>()
            .saturating_add(parts.capacity().saturating_mul(size_of::<i64>()));
        let alloc = alloc_lua(lua, heap)?;
        Ok(Self(Rc::new(TrackedInner {
            value: parts,
            _alloc: alloc,
        })))
    }

    pub(crate) fn get(&self) -> &[i64] {
        &self.0.value
    }

    pub(crate) fn stats(&self) -> Stats {
        Stats {
            child_height: 0,
            expanded_nodes: self.0.value.len(),
            expanded_bytes: 0,
        }
    }
}

/// Shared metadata value.
#[allow(
    clippy::enum_variant_names,
    reason = "the variants keep the names of the `MetaValue` constructors of the Pandoc AST"
)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SMetaValue {
    MetaMap(OrderedMap<SMetaValue>),
    MetaList(Vec<SMetaValue>),
    MetaBool(bool),
    MetaString(Text),
    MetaInlines(Vec<SInline>),
    MetaBlocks(Vec<SBlock>),
}

fn meta_map_to_ast(map: &OrderedMap<SMetaValue>) -> OrderedMap<MetaValue> {
    let mut out = OrderedMap::new();
    for (key, value) in map {
        out.insert(key.clone(), value.to_ast());
    }
    out
}

impl SMetaValue {
    pub(crate) fn from_ast(lua: &Lua, value: &MetaValue) -> Peek<Self> {
        crate::bridge::ensure_stack(0)?;
        Ok(match value {
            MetaValue::MetaMap(map) => {
                let mut out = OrderedMap::new();
                for (k, v) in map {
                    out.insert(k.clone(), Self::from_ast(lua, v)?);
                }
                SMetaValue::MetaMap(out)
            }
            MetaValue::MetaList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(Self::from_ast(lua, item)?);
                }
                SMetaValue::MetaList(out)
            }
            MetaValue::MetaBool(b) => SMetaValue::MetaBool(*b),
            MetaValue::MetaString(s) => SMetaValue::MetaString(s.clone()),
            MetaValue::MetaInlines(items) => SMetaValue::MetaInlines(inlines_from_ast(lua, items)?),
            MetaValue::MetaBlocks(items) => SMetaValue::MetaBlocks(blocks_from_ast(lua, items)?),
        })
    }

    pub(crate) fn to_ast(&self) -> MetaValue {
        match self {
            SMetaValue::MetaMap(map) => MetaValue::MetaMap(meta_map_to_ast(map)),
            SMetaValue::MetaList(items) => {
                MetaValue::MetaList(items.iter().map(Self::to_ast).collect())
            }
            SMetaValue::MetaBool(b) => MetaValue::MetaBool(*b),
            SMetaValue::MetaString(s) => MetaValue::MetaString(s.clone()),
            SMetaValue::MetaInlines(items) => MetaValue::MetaInlines(inlines_to_ast(items)),
            SMetaValue::MetaBlocks(items) => MetaValue::MetaBlocks(blocks_to_ast(items)),
        }
    }

    pub(crate) fn stats(&self) -> (u32, usize, usize, usize) {
        match self {
            SMetaValue::MetaMap(map) => {
                let mut depth = 1u32;
                let mut nodes = 1usize;
                let mut bytes = 0usize;
                let mut heap = size_of::<Self>();
                for (k, v) in map {
                    let (d, n, b, h) = v.stats();
                    depth = depth.max(d.saturating_add(1));
                    nodes = nodes.saturating_add(1).saturating_add(n);
                    bytes = bytes.saturating_add(k.len()).saturating_add(b);
                    heap = heap
                        .saturating_add(size_of::<(Text, SMetaValue)>())
                        .saturating_add(k.len())
                        .saturating_add(h);
                }
                (depth, nodes, bytes, heap)
            }
            SMetaValue::MetaList(items) => {
                let mut depth = 1u32;
                let mut nodes = 1usize;
                let mut bytes = 0usize;
                let mut heap = size_of::<Self>()
                    .saturating_add(items.capacity().saturating_mul(size_of::<SMetaValue>()));
                for item in items {
                    let (d, n, b, h) = item.stats();
                    depth = depth.max(d.saturating_add(1));
                    nodes = nodes.saturating_add(n);
                    bytes = bytes.saturating_add(b);
                    heap = heap.saturating_add(h);
                }
                (depth, nodes, bytes, heap)
            }
            SMetaValue::MetaBool(_) => (1, 1, 0, size_of::<Self>()),
            SMetaValue::MetaString(s) => (1, 2, s.len(), size_of::<Self>().saturating_add(s.len())),
            SMetaValue::MetaInlines(items) => {
                let ls = inlines_stats(items);
                (
                    ls.list_height.max(1),
                    1usize.saturating_add(ls.expanded_nodes),
                    ls.expanded_bytes,
                    size_of::<Self>()
                        .saturating_add(items.capacity().saturating_mul(size_of::<SInline>())),
                )
            }
            SMetaValue::MetaBlocks(items) => {
                let ls = blocks_stats(items);
                (
                    ls.list_height.max(1),
                    1usize.saturating_add(ls.expanded_nodes),
                    ls.expanded_bytes,
                    size_of::<Self>()
                        .saturating_add(items.capacity().saturating_mul(size_of::<SBlock>())),
                )
            }
        }
    }
}

/// Shared metadata map.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SMeta(pub(crate) OrderedMap<SMetaValue>);

impl SMeta {
    pub(crate) fn from_ast(lua: &Lua, meta: &Meta) -> Peek<Self> {
        let mut out = OrderedMap::new();
        for (k, v) in &meta.0 {
            out.insert(k.clone(), SMetaValue::from_ast(lua, v)?);
        }
        Ok(Self(out))
    }

    pub(crate) fn to_ast(&self) -> Meta {
        Meta(meta_map_to_ast(&self.0))
    }

    pub(crate) fn stats(&self) -> (u32, usize, usize, usize) {
        let mut depth = 0u32;
        let mut nodes = 0usize;
        let mut bytes = 0usize;
        let mut heap = 0usize;
        for (k, v) in &self.0 {
            let (d, n, b, h) = v.stats();
            depth = depth.max(d);
            nodes = nodes.saturating_add(1).saturating_add(n);
            bytes = bytes.saturating_add(k.len()).saturating_add(b);
            heap = heap
                .saturating_add(size_of::<(Text, SMetaValue)>())
                .saturating_add(k.len())
                .saturating_add(h);
        }
        (depth, nodes, bytes, heap)
    }
}

/// Shared `Pandoc` document payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SPandocData {
    pub(crate) meta: SMeta,
    pub(crate) blocks: Vec<SBlock>,
}

/// Reference-counted copy-on-write `Pandoc`.
pub(crate) type SPandoc = Shared<SPandocData>;

impl Measure for SPandocData {
    fn measure(&self) -> (Stats, usize) {
        let (md, mn, mb, mh) = self.meta.stats();
        let bs = blocks_stats(&self.blocks);
        let stats = Stats {
            child_height: md.max(bs.list_height),
            expanded_nodes: mn.saturating_add(bs.expanded_nodes),
            expanded_bytes: mb.saturating_add(bs.expanded_bytes),
        };
        let heap = size_of::<SharedInner<Self>>()
            .saturating_add(mh)
            .saturating_add(self.blocks.capacity().saturating_mul(size_of::<SBlock>()));
        (stats, heap)
    }
}

impl SPandoc {
    pub(crate) fn from_ast(lua: &Lua, doc: &Pandoc) -> Peek<Self> {
        Self::new_lua(
            lua,
            SPandocData {
                meta: SMeta::from_ast(lua, &doc.meta)?,
                blocks: blocks_from_ast(lua, &doc.blocks)?,
            },
        )
    }

    pub(crate) fn to_ast(&self) -> Pandoc {
        Pandoc {
            meta: self.data().meta.to_ast(),
            blocks: blocks_to_ast(&self.data().blocks),
        }
    }

    /// Memoized `O(unique nodes)` estimate of writer indentation amplification
    /// and wide-table padding bytes before expanding shared AST nodes.
    pub(crate) fn write_work_estimate(&self) -> (usize, usize) {
        use std::collections::HashMap;

        enum Frame<'a> {
            VisitBlock(&'a SBlock),
            FinishBlock(&'a SBlock),
            VisitInline(&'a SInline),
            FinishInline(&'a SInline),
        }

        fn push_table_blocks<'a>(stack: &mut Vec<Frame<'a>>, table: &'a STable) {
            for b in &table.caption.data().long {
                stack.push(Frame::VisitBlock(b));
            }
            if let Some(short) = &table.caption.data().short {
                for i in short {
                    stack.push(Frame::VisitInline(i));
                }
            }
            for row in table
                .head
                .data()
                .rows
                .iter()
                .chain(
                    table
                        .bodies
                        .iter()
                        .flat_map(|body| body.data().head.iter().chain(body.data().body.iter())),
                )
                .chain(table.foot.data().rows.iter())
            {
                for cell in &row.data().cells {
                    for b in &cell.data().content {
                        stack.push(Frame::VisitBlock(b));
                    }
                }
            }
        }

        let mut block_memo: HashMap<usize, (usize, usize)> = HashMap::new();
        let mut inline_memo: HashMap<usize, (usize, usize)> = HashMap::new();
        let mut stack: Vec<Frame<'_>> = Vec::new();

        for b in &self.data().blocks {
            stack.push(Frame::VisitBlock(b));
        }
        let mut meta_stack: Vec<&SMetaValue> = self.data().meta.0.values().collect();
        while let Some(mv) = meta_stack.pop() {
            match mv {
                SMetaValue::MetaMap(m) => meta_stack.extend(m.values()),
                SMetaValue::MetaList(list) => meta_stack.extend(list.iter()),
                SMetaValue::MetaBlocks(bs) => {
                    for b in bs {
                        stack.push(Frame::VisitBlock(b));
                    }
                }
                SMetaValue::MetaInlines(is) => {
                    for i in is {
                        stack.push(Frame::VisitInline(i));
                    }
                }
                SMetaValue::MetaBool(_) | SMetaValue::MetaString(_) => {}
            }
        }

        while let Some(frame) = stack.pop() {
            match frame {
                Frame::VisitBlock(b) => {
                    if block_memo.contains_key(&b.ptr_id()) {
                        continue;
                    }
                    stack.push(Frame::FinishBlock(b));
                    match b.data() {
                        SBlockKind::Plain(is)
                        | SBlockKind::Para(is)
                        | SBlockKind::Header(_, _, is) => {
                            for i in is {
                                stack.push(Frame::VisitInline(i));
                            }
                        }
                        SBlockKind::LineBlock(lines) => {
                            for line in lines {
                                for i in line {
                                    stack.push(Frame::VisitInline(i));
                                }
                            }
                        }
                        SBlockKind::BlockQuote(bs) | SBlockKind::Div(_, bs) => {
                            for child in bs {
                                stack.push(Frame::VisitBlock(child));
                            }
                        }
                        SBlockKind::Figure(_, cap, bs) => {
                            if let Some(short) = &cap.data().short {
                                for i in short {
                                    stack.push(Frame::VisitInline(i));
                                }
                            }
                            for child in cap.data().long.iter().chain(bs.iter()) {
                                stack.push(Frame::VisitBlock(child));
                            }
                        }
                        SBlockKind::BulletList(items) | SBlockKind::OrderedList(_, items) => {
                            for item in items {
                                for child in item {
                                    stack.push(Frame::VisitBlock(child));
                                }
                            }
                        }
                        SBlockKind::DefinitionList(items) => {
                            for (term, defs) in items {
                                for i in term {
                                    stack.push(Frame::VisitInline(i));
                                }
                                for def in defs {
                                    for child in def {
                                        stack.push(Frame::VisitBlock(child));
                                    }
                                }
                            }
                        }
                        SBlockKind::Table(table) => push_table_blocks(&mut stack, table),
                        SBlockKind::CodeBlock(..)
                        | SBlockKind::RawBlock(..)
                        | SBlockKind::HorizontalRule => {}
                    }
                }
                Frame::FinishBlock(b) => {
                    if block_memo.contains_key(&b.ptr_id()) {
                        continue;
                    }
                    let sum_inlines = |is: &[SInline], memo: &HashMap<usize, (usize, usize)>| {
                        is.iter().fold((0usize, 0usize), |(w, p), i| {
                            let (iw, ip) = memo.get(&i.ptr_id()).copied().unwrap_or((0, 0));
                            (w.saturating_add(iw), p.saturating_add(ip))
                        })
                    };
                    let sum_nested_blocks =
                        |bs: &[SBlock], memo: &HashMap<usize, (usize, usize)>| {
                            bs.iter().fold((0usize, 0usize), |(w, p), c| {
                                let (cw, cp) = memo.get(&c.ptr_id()).copied().unwrap_or((0, 0));
                                (
                                    w.saturating_add(cw)
                                        .saturating_add(c.stats().expanded_nodes),
                                    p.saturating_add(cp),
                                )
                            })
                        };
                    let result = match b.data() {
                        SBlockKind::Plain(is)
                        | SBlockKind::Para(is)
                        | SBlockKind::Header(_, _, is) => sum_inlines(is, &inline_memo),
                        SBlockKind::LineBlock(lines) => {
                            lines.iter().fold((0usize, 0usize), |(w, p), line| {
                                let (lw, lp) = sum_inlines(line, &inline_memo);
                                (w.saturating_add(lw), p.saturating_add(lp))
                            })
                        }
                        SBlockKind::BlockQuote(bs) | SBlockKind::Div(_, bs) => {
                            sum_nested_blocks(bs, &block_memo)
                        }
                        SBlockKind::Figure(_, cap, bs) => {
                            let (sw, sp) = cap
                                .data()
                                .short
                                .as_deref()
                                .map_or((0, 0), |is| sum_inlines(is, &inline_memo));
                            let (lw, lp) = sum_nested_blocks(&cap.data().long, &block_memo);
                            let (bw, bp) = sum_nested_blocks(bs, &block_memo);
                            (
                                sw.saturating_add(lw).saturating_add(bw),
                                sp.saturating_add(lp).saturating_add(bp),
                            )
                        }
                        SBlockKind::BulletList(items) | SBlockKind::OrderedList(_, items) => {
                            items.iter().fold((0usize, 0usize), |(w, p), item| {
                                let (iw, ip) = sum_nested_blocks(item, &block_memo);
                                (w.saturating_add(iw), p.saturating_add(ip))
                            })
                        }
                        SBlockKind::DefinitionList(items) => {
                            items.iter().fold((0usize, 0usize), |(w, p), (term, defs)| {
                                let (tw, tp) = sum_inlines(term, &inline_memo);
                                let (dw, dp) =
                                    defs.iter().fold((0usize, 0usize), |(aw, ap), def| {
                                        let (bw, bp) = sum_nested_blocks(def, &block_memo);
                                        (aw.saturating_add(bw), ap.saturating_add(bp))
                                    });
                                (
                                    w.saturating_add(tw).saturating_add(dw),
                                    p.saturating_add(tp).saturating_add(dp),
                                )
                            })
                        }
                        SBlockKind::Table(table) => {
                            let (mut work, mut pad) = table
                                .caption
                                .data()
                                .short
                                .as_deref()
                                .map_or((0, 0), |is| sum_inlines(is, &inline_memo));
                            let (lw, lp) =
                                sum_nested_blocks(&table.caption.data().long, &block_memo);
                            work = work.saturating_add(lw);
                            pad = pad.saturating_add(lp);
                            let mut total_rows = 0usize;
                            let mut max_cell_bytes = 0usize;
                            for row in table
                                .head
                                .data()
                                .rows
                                .iter()
                                .chain(table.bodies.iter().flat_map(|body| {
                                    body.data().head.iter().chain(body.data().body.iter())
                                }))
                                .chain(table.foot.data().rows.iter())
                            {
                                total_rows = total_rows.saturating_add(1);
                                for cell in &row.data().cells {
                                    max_cell_bytes =
                                        max_cell_bytes.max(cell.stats().expanded_bytes);
                                    let (cw, cp) =
                                        sum_nested_blocks(&cell.data().content, &block_memo);
                                    work = work.saturating_add(cw);
                                    pad = pad.saturating_add(cp);
                                }
                            }
                            let table_pad = total_rows.saturating_mul(max_cell_bytes);
                            (work, pad.saturating_add(table_pad))
                        }
                        SBlockKind::CodeBlock(..)
                        | SBlockKind::RawBlock(..)
                        | SBlockKind::HorizontalRule => (0, 0),
                    };
                    block_memo.insert(b.ptr_id(), result);
                }
                Frame::VisitInline(i) => {
                    if inline_memo.contains_key(&i.ptr_id()) {
                        continue;
                    }
                    stack.push(Frame::FinishInline(i));
                    match i.data() {
                        SInlineKind::Emph(cs)
                        | SInlineKind::Underline(cs)
                        | SInlineKind::Strong(cs)
                        | SInlineKind::Strikeout(cs)
                        | SInlineKind::Superscript(cs)
                        | SInlineKind::Subscript(cs)
                        | SInlineKind::SmallCaps(cs)
                        | SInlineKind::Quoted(_, cs)
                        | SInlineKind::Link(_, cs, _)
                        | SInlineKind::Image(_, cs, _)
                        | SInlineKind::Span(_, cs) => {
                            for c in cs {
                                stack.push(Frame::VisitInline(c));
                            }
                        }
                        SInlineKind::Cite(cits, cs) => {
                            for cit in cits {
                                for c in cit.data().prefix.iter().chain(cit.data().suffix.iter()) {
                                    stack.push(Frame::VisitInline(c));
                                }
                            }
                            for c in cs {
                                stack.push(Frame::VisitInline(c));
                            }
                        }
                        SInlineKind::Note(bs) => {
                            for b in bs {
                                stack.push(Frame::VisitBlock(b));
                            }
                        }
                        SInlineKind::Str(_)
                        | SInlineKind::Space
                        | SInlineKind::SoftBreak
                        | SInlineKind::LineBreak
                        | SInlineKind::Code(..)
                        | SInlineKind::Math(..)
                        | SInlineKind::RawInline(..) => {}
                    }
                }
                Frame::FinishInline(i) => {
                    if inline_memo.contains_key(&i.ptr_id()) {
                        continue;
                    }
                    let sum_nested_inlines =
                        |cs: &[SInline], memo: &HashMap<usize, (usize, usize)>| {
                            cs.iter().fold((0usize, 0usize), |(w, p), c| {
                                let (cw, cp) = memo.get(&c.ptr_id()).copied().unwrap_or((0, 0));
                                (
                                    w.saturating_add(cw)
                                        .saturating_add(c.stats().expanded_nodes),
                                    p.saturating_add(cp),
                                )
                            })
                        };
                    let result = match i.data() {
                        SInlineKind::Emph(cs)
                        | SInlineKind::Underline(cs)
                        | SInlineKind::Strong(cs)
                        | SInlineKind::Strikeout(cs)
                        | SInlineKind::Superscript(cs)
                        | SInlineKind::Subscript(cs)
                        | SInlineKind::SmallCaps(cs)
                        | SInlineKind::Quoted(_, cs)
                        | SInlineKind::Link(_, cs, _)
                        | SInlineKind::Image(_, cs, _)
                        | SInlineKind::Span(_, cs) => sum_nested_inlines(cs, &inline_memo),
                        SInlineKind::Cite(cits, cs) => {
                            let (mut w, mut p) = sum_nested_inlines(cs, &inline_memo);
                            for cit in cits {
                                let (pw, pp) = sum_nested_inlines(&cit.data().prefix, &inline_memo);
                                let (sw, sp) = sum_nested_inlines(&cit.data().suffix, &inline_memo);
                                w = w.saturating_add(pw).saturating_add(sw);
                                p = p.saturating_add(pp).saturating_add(sp);
                            }
                            (w, p)
                        }
                        SInlineKind::Note(bs) => bs.iter().fold((0usize, 0usize), |(w, p), b| {
                            let (bw, bp) = block_memo.get(&b.ptr_id()).copied().unwrap_or((0, 0));
                            (
                                w.saturating_add(bw)
                                    .saturating_add(b.stats().expanded_nodes),
                                p.saturating_add(bp),
                            )
                        }),
                        SInlineKind::Str(_)
                        | SInlineKind::Space
                        | SInlineKind::SoftBreak
                        | SInlineKind::LineBreak
                        | SInlineKind::Code(..)
                        | SInlineKind::Math(..)
                        | SInlineKind::RawInline(..) => (0, 0),
                    };
                    inline_memo.insert(i.ptr_id(), result);
                }
            }
        }

        let mut total_work = 0usize;
        let mut total_pad = 0usize;
        for b in &self.data().blocks {
            let (w, p) = block_memo.get(&b.ptr_id()).copied().unwrap_or((0, 0));
            total_work = total_work.saturating_add(w);
            total_pad = total_pad.saturating_add(p);
        }
        let mut meta_walk: Vec<&SMetaValue> = self.data().meta.0.values().collect();
        while let Some(mv) = meta_walk.pop() {
            match mv {
                SMetaValue::MetaMap(m) => meta_walk.extend(m.values()),
                SMetaValue::MetaList(list) => meta_walk.extend(list.iter()),
                SMetaValue::MetaBlocks(bs) => {
                    for b in bs {
                        let (w, p) = block_memo.get(&b.ptr_id()).copied().unwrap_or((0, 0));
                        total_work = total_work.saturating_add(w);
                        total_pad = total_pad.saturating_add(p);
                    }
                }
                SMetaValue::MetaInlines(is) => {
                    for i in is {
                        let (w, p) = inline_memo.get(&i.ptr_id()).copied().unwrap_or((0, 0));
                        total_work = total_work.saturating_add(w);
                        total_pad = total_pad.saturating_add(p);
                    }
                }
                SMetaValue::MetaBool(_) | SMetaValue::MetaString(_) => {}
            }
        }
        (total_work, total_pad)
    }
}
