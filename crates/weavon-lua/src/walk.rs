//! The application of a Lua filter to a document or to a part of it.
//!
//! Sources: the traversal rules of `doc/lua-filters.md` of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, the
//! files `Marshal/Filter.hs` and `Marshal/Shared.hs` of `pandoc-lua-marshal`
//! 0.3.2.1 (MIT), and the oracle matrix `tests/replay/walk.txt`, which
//! also gives the order of the nodes. No file of `pandoc-types` is a source
//! of this module or of its submodules.
//!
//! A typewise walk makes four passes over the tree, each from the leaves to
//! the root: the inline element functions, `Inlines`, the block element
//! functions, `Blocks`. Then `Meta` and `Pandoc` run. A topdown walk makes
//! one pass from the root: the function of a list or an element runs before
//! the walk enters it, and `false` as the second result stops the descent.
//!
//! Walks operate directly on the copy-on-write shared tree (`crate::tree`):
//! unchanged callbacks and unchanged subtrees do zero cloning and zero parent
//! rebuilding, so traversing a deep tree stays linear in node count.

use mlua::{Function, Lua, MultiValue, ObjectLike, Value};
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::source::NodeRef;
use weavon_ast::{Block, Inline, Meta, MetaValue, Pandoc};

use crate::peek::{Cx, Peek, PeekError, depth_message, lua_type_name};
use crate::push;
use crate::tree::{Field, Fields, Kind, List, Map, Node, Stats, list_stats, value_stats};
use crate::typed::{cache_of, with_node};

mod traversal;

/// How a filter walks the tree: the field `traverse` of the filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    Typewise,
    Topdown,
}

/// The four passes of a typewise walk, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    InlineElements,
    InlineLists,
    BlockElements,
    BlockLists,
}

const PASSES: [Pass; 4] = [
    Pass::InlineElements,
    Pass::InlineLists,
    Pass::BlockElements,
    Pass::BlockLists,
];

// The filter functions that are no element have these positions after the
// elements in `src/meta_tables.txt`. `List` is an offset for the first four.
const LISTS: usize = Kind::Str as usize + 1;
const ANY_ELEMENT: usize = LISTS + 2;
const META: usize = ANY_ELEMENT + 2;
const PANDOC: usize = META + 1;

/// One filter: its traversal order and the function for each name of
/// `src/meta_tables.txt`. The names of the elements have the order of `Kind`.
pub(crate) struct Filter {
    order: Order,
    functions: Vec<Option<Function>>,
}

impl Filter {
    /// Reads a filter. Lua indexes the value, as `lua_getfield` does: a
    /// table or a userdata value with `__index` can be a filter, a string
    /// is an empty filter, and each other value gives the error of Lua.
    pub(crate) fn peek(value: &Value) -> Peek<Filter> {
        let get = |key: &str| -> Peek<Value> {
            match value {
                Value::Table(table) => Ok(crate::push::get_value(table, key)?),
                Value::UserData(userdata) => Ok(userdata.get::<Value>(key)?),
                Value::String(_) => Ok(Value::Nil),
                other => Err(PeekError::throw(say!(
                    "attempt to index a {} value",
                    lua_type_name(other)
                ))),
            }
        };
        let order = match get("traverse")? {
            Value::String(text) if text.as_bytes() == b"topdown" => Order::Topdown,
            _ => Order::Typewise,
        };
        let mut functions = Vec::with_capacity(PANDOC + 1);
        for name in crate::chunks::lookup_order().split(' ') {
            functions.push(match get(name)? {
                Value::Function(function) => Some(function),
                _ => None,
            });
        }
        Ok(Filter { order, functions })
    }

    fn function(&self, position: usize) -> Option<&Function> {
        self.functions.get(position)?.as_ref()
    }

    fn for_list(&self, list: List) -> Option<&Function> {
        self.function(LISTS + list as usize)
    }

    fn for_element(&self, list: List, element: &Node) -> Option<&Function> {
        self.function(element.kind() as usize)
            .or_else(|| self.function(ANY_ELEMENT + list as usize))
    }

    fn runs(&self, pass: Pass) -> bool {
        let first_inline = Kind::Plain as usize + 1;
        let elements = match pass {
            Pass::InlineElements => first_inline..LISTS,
            Pass::BlockElements => 0..first_inline,
            Pass::InlineLists => return self.for_list(List::Inlines).is_some(),
            Pass::BlockLists => return self.for_list(List::Blocks).is_some(),
        };
        let any = if pass == Pass::InlineElements {
            List::Inlines
        } else {
            List::Blocks
        };
        let any = self.function(ANY_ELEMENT + any as usize);
        any.is_some() || self.functions.at(elements).iter().any(Option::is_some)
    }
}

fn depth_error(cx: &Cx) -> PeekError {
    PeekError::throw(depth_message(cx.max_depth))
}

fn enter_level(cx: &Cx, level: usize) -> Peek<()> {
    if level > cx.max_depth {
        return Err(depth_error(cx));
    }
    crate::bridge::ensure_stack(0)?;
    Ok(())
}

/// Checks that each element of a raw `weavon_ast` tree is at most at the
/// depth limit when `nodes` are at `level`. The recursion stops at the limit.
fn check_nodes(cx: &Cx, nodes: &[NodeRef], level: usize) -> Peek<()> {
    for node in nodes {
        // Most nodes are words and spaces, which have no children.
        if let NodeRef::Inline(Inline::Str(_) | Inline::Space | Inline::SoftBreak) = node {
            if level > cx.max_depth {
                return Err(depth_error(cx));
            }
            continue;
        }
        let mut children = node.children();
        match node {
            NodeRef::Inline(Inline::Cite(cite)) => {
                for citation in &cite.0 {
                    children.push(NodeRef::Term(&citation.prefix));
                    children.push(NodeRef::Term(&citation.suffix));
                }
            }
            NodeRef::Caption(caption) => {
                children.extend(caption.short.iter().map(|short| NodeRef::Term(short)));
            }
            _ => {}
        }
        // An item, a cell or a caption is no level of its own.
        let mut below = level;
        if !node.kind().is_part() {
            enter_level(cx, level)?;
            below += 1;
        }
        check_nodes(cx, &children, below)?;
    }
    Ok(())
}

fn check_meta_value(cx: &Cx, value: &MetaValue, level: usize) -> Peek<()> {
    enter_level(cx, level)?;
    let nested = |item| check_meta_value(cx, item, level + 1);
    match value {
        MetaValue::MetaMap(map) => map.values().try_for_each(nested),
        MetaValue::MetaList(items) => items.iter().try_for_each(nested),
        MetaValue::MetaInlines(items) => check_nodes(cx, &[NodeRef::Term(items)], level),
        MetaValue::MetaBlocks(items) => check_nodes(cx, &[NodeRef::Item(items)], level),
        MetaValue::MetaBool(_) | MetaValue::MetaString(_) => Ok(()),
    }
}

/// Checks that a list of raw `weavon_ast` blocks is not nested deeper than the limit.
pub(crate) fn check_blocks(cx: &Cx, blocks: &[Block]) -> Peek<()> {
    check_nodes(cx, &[NodeRef::Item(blocks)], 1)
}

/// Checks that a raw `weavon_ast` document is not nested deeper than the limit.
pub(crate) fn check_document(cx: &Cx, doc: &Pandoc) -> Peek<()> {
    let Meta(meta) = &doc.meta;
    meta.values()
        .try_for_each(|value| check_meta_value(cx, value, 1))?;
    check_blocks(cx, &doc.blocks)
}

/// Checks that a value of the `pandoc` module is not nested deeper than the
/// limit, using the height that the node has.
pub(crate) fn check_node(cx: &Cx, node: &Node) -> Peek<()> {
    check_height(cx, usize::from(node.kind().is_element()), node.stats())
}

/// Checks a subtree or a list whose parent is at `level`.
fn check_height(cx: &Cx, level: usize, stats: Stats) -> Peek<()> {
    if level.saturating_add(stats.height as usize) > cx.max_depth {
        return Err(depth_error(cx));
    }
    Ok(())
}

fn check_items_at(cx: &Cx, items: &[Node], level: usize) -> Peek<()> {
    let stats = list_stats(items);
    if !items.is_empty() {
        check_height(cx, level.saturating_sub(1), stats)?;
    }
    cx.check_stats(stats)
}

/// Calls one filter function with one argument. Returns the first result
/// and whether the walk enters the result: a second result `false` stops
/// it.
#[cfg_attr(weavon_dist, optimize(speed))]
fn call(cx: &Cx, function: &Function, argument: Value) -> Peek<(Value, bool)> {
    let mut results = crate::bridge::pcall_traced(
        cx.lua,
        Value::Function(function.clone()),
        MultiValue::from_iter([argument]),
    )?
    .map_err(PeekError::throw)?
    .into_iter();
    let first = results.next().unwrap_or(Value::Nil);
    let descend = !matches!(results.next(), Some(Value::Boolean(false)));
    Ok((first, descend))
}

fn is_unchanged_userdata(lua: &Lua, value: &Value, predicate: impl FnOnce(&Node) -> bool) -> bool {
    if cache_of(lua, value).is_some_and(|cache| !cache.is_empty()) {
        return false;
    }
    with_node(lua, value, predicate).unwrap_or(false)
}

/// Calls the function of an element. The new elements are `None` when the
/// function returns `nil` or the unchanged element.
fn splice(
    cx: &Cx,
    list: List,
    function: &Function,
    item: &Node,
) -> Peek<(Option<Vec<Node>>, bool)> {
    let (result, descend) = call(cx, function, push::node(cx.lua, item)?)?;
    if result.is_nil() || is_unchanged_userdata(cx.lua, &result, |node| node.ptr_eq(item)) {
        return Ok((None, descend));
    }
    Ok((Some(list.peek(cx, &result)?), descend))
}

/// Applies the `Inlines` or `Blocks` callback to a list. Returns
/// `(Some(new), descend)` only when the list actually changed.
fn apply_to_list(
    cx: &Cx,
    list: List,
    function: &Function,
    items: &[Node],
    level: usize,
) -> Peek<(Option<Vec<Node>>, bool)> {
    let (result, descend) = call(cx, function, push::nodes(cx.lua, list.name(), items)?)?;
    if result.is_nil() {
        return Ok((None, descend));
    }
    let new = list.peek(cx, &result)?;
    let unchanged = new.len() == items.len() && new.iter().zip(items).all(|(a, b)| a.ptr_eq(b));
    if unchanged {
        return Ok((None, descend));
    }
    check_items_at(cx, &new, level)?;
    Ok((Some(new), descend))
}

/// A list that a walk copies only when an item of it changes.
struct ListEdit<'a, T> {
    items: &'a [T],
    out: Option<Vec<T>>,
}

impl<'a, T: Clone> ListEdit<'a, T> {
    fn new(items: &'a [T]) -> Self {
        ListEdit { items, out: None }
    }

    /// The new list, which starts with the items before `index`.
    #[inline(never)]
    fn changed(&mut self, index: usize) -> &mut Vec<T> {
        self.out.get_or_insert_with(|| {
            let mut copy = Vec::with_capacity(self.items.len());
            copy.extend_from_slice(self.items.at(..index));
            copy
        })
    }

    /// Puts `new` in the place of the item at `index`, or keeps `item`.
    #[inline(never)]
    fn put(&mut self, index: usize, item: &T, new: Option<T>) {
        if let Some(new) = new {
            self.changed(index).push(new);
        } else if let Some(out) = self.out.as_mut() {
            out.push(item.clone());
        }
    }
}

/// Copy-on-write map over a slice: returns `Ok(None)` without allocation when
/// `f` returns `Ok(None)` for every item.
fn walk_vec<T: Clone>(
    items: &[T],
    mut f: impl FnMut(&T) -> Peek<Option<T>>,
) -> Peek<Option<Vec<T>>> {
    let mut edit = ListEdit::new(items);
    for (index, item) in items.iter().enumerate() {
        let new = f(item)?;
        edit.put(index, item, new);
    }
    Ok(edit.out)
}

/// One walk of a filter over a tree.
pub(crate) struct Walk<'a> {
    cx: &'a Cx<'a>,
    filter: &'a Filter,
    /// The pass of a typewise walk. A topdown walk has no pass.
    pass: Option<Pass>,
}

impl Walk<'_> {
    /// Applies the filter to the inlines and the blocks below a node, but not
    /// to the node itself. The lists of the node are at `level`. The result is
    /// `None` when nothing changes.
    fn node(&self, node: &Node, level: usize) -> Peek<Option<Node>> {
        let mut changed: Option<Fields> = None;
        let count = node.fields().len();
        for step in 0..count {
            // Pandoc goes through the other types from their last field to
            // their first: the citations of a `Cite` come before its content.
            let index = match node.kind() {
                Kind::Table | Kind::Citation => step,
                _ => count - 1 - step,
            };
            if let Some(field) = node.fields().get(index)
                && let Some(new) = self.field(field, level)?
                && let Some(slot) =
                    (changed.get_or_insert_with(|| node.clone_fields())).get_mut(index)
            {
                *slot = new;
            }
        }
        match changed {
            Some(fields) => Node::from_fields(self.cx, node.kind(), fields).map(Some),
            None => Ok(None),
        }
    }

    fn field(&self, field: &Field, level: usize) -> Peek<Option<Field>> {
        let inlines = |items: &Vec<Node>| self.list(List::Inlines, items, level);
        let blocks = |items: &Vec<Node>| self.list(List::Blocks, items, level);
        Ok(match field {
            Field::Inlines(items) => inlines(items)?.map(Field::Inlines),
            Field::Blocks(items) => blocks(items)?.map(Field::Blocks),
            Field::Lines(lines) => walk_vec(lines, inlines)?.map(Field::Lines),
            Field::Items(items) => walk_vec(items, blocks)?.map(Field::Items),
            Field::Definitions(items) => walk_vec(items, |(term, definitions)| {
                let new_term = inlines(term)?;
                let new_definitions = walk_vec(definitions, blocks)?;
                if new_term.is_none() && new_definitions.is_none() {
                    return Ok(None);
                }
                Ok(Some((
                    new_term.unwrap_or_else(|| term.clone()),
                    new_definitions.unwrap_or_else(|| definitions.clone()),
                )))
            })?
            .map(Field::Definitions),
            Field::Node(node) => self.node(node, level)?.map(Field::Node),
            Field::Nodes(nodes) => {
                walk_vec(nodes, |node| self.node(node, level))?.map(Field::Nodes)
            }
            Field::List(values) => {
                walk_vec(values, |value| self.value(value, level + 1))?.map(Field::List)
            }
            Field::Map(map) => self.map(map, level + 1)?.map(Field::Map),
            Field::Meta(map) => self.map(map, level)?.map(Field::Meta),
            _ => None,
        })
    }

    /// Walks a metadata value at `level`.
    fn value(&self, value: &Field, level: usize) -> Peek<Option<Field>> {
        enter_level(self.cx, level)?;
        self.field(value, level)
    }

    fn map(&self, map: &Map, level: usize) -> Peek<Option<Box<Map>>> {
        let mut changed: Option<Box<Map>> = None;
        for (key, value) in map {
            if let Some(new) = self.value(value, level)? {
                (changed.get_or_insert_with(|| Box::new(map.clone()))).insert(key.clone(), new);
            }
        }
        Ok(changed)
    }

    fn list(&self, list: List, items: &[Node], level: usize) -> Peek<Option<Vec<Node>>> {
        match self.pass {
            Some(pass) => self.bottom_up(pass, list, items, level),
            None => self.top_down(list, items, level),
        }
    }
}

/// Calls `walk` for each pass of a filter.
pub(crate) fn passes(
    cx: &Cx,
    filter: &Filter,
    mut walk: impl FnMut(&Walk) -> Peek<()>,
) -> Peek<()> {
    if filter.order == Order::Topdown {
        return walk(&Walk {
            cx,
            filter,
            pass: None,
        });
    }
    for pass in PASSES.into_iter().filter(|pass| filter.runs(*pass)) {
        walk(&Walk {
            cx,
            filter,
            pass: Some(pass),
        })?;
    }
    Ok(())
}

/// Applies a filter to the inlines and the blocks below a node.
pub(crate) fn walk_below(cx: &Cx, filter: &Filter, node: &mut Node) -> Peek<()> {
    let level = 1 + usize::from(node.kind().is_element());
    passes(cx, filter, |walk| {
        if let Some(changed) = walk.node(node, level)? {
            *node = changed;
        }
        Ok(())
    })
}

/// Applies a filter to a list and to the elements below it.
pub(crate) fn walk_list(cx: &Cx, filter: &Filter, list: List, items: &mut Vec<Node>) -> Peek<()> {
    passes(cx, filter, |walk| {
        if let Some(changed) = walk.list(list, items, 1)? {
            *items = changed;
        }
        Ok(())
    })
}

/// Applies the function `Meta` of a filter.
fn apply_meta(cx: &Cx, filter: &Filter, doc: &mut Node) -> Peek<()> {
    if let Some(function) = filter.function(META)
        && let [blocks, meta] = doc.fields()
    {
        let (result, _) = call(cx, function, push::field(cx.lua, meta)?)?;
        if !result.is_nil() {
            let meta = Field::Meta(cx.smeta(&result)?);
            let stats = value_stats(&meta);
            check_height(cx, 0, stats)?;
            cx.check_stats(stats)?;
            *doc = Node::new(cx, Kind::Pandoc, [blocks.clone(), meta])?;
        }
    }
    Ok(())
}

/// Applies the function `Pandoc` of a filter.
fn apply_pandoc(cx: &Cx, filter: &Filter, doc: &mut Node) -> Peek<()> {
    if let Some(function) = filter.function(PANDOC) {
        let (result, _) = call(cx, function, push::node(cx.lua, doc)?)?;
        if !result.is_nil() && !is_unchanged_userdata(cx.lua, &result, |node| node.ptr_eq(doc)) {
            let new = cx.spandoc(&result)?;
            check_node(cx, &new)?;
            *doc = new;
        }
    }
    Ok(())
}

/// Applies a filter to a whole shared document: the walk of the metadata and
/// the blocks, and the functions `Meta` and `Pandoc`.
pub(crate) fn apply_fully(cx: &Cx, filter: &Filter, doc: &mut Node) -> Peek<()> {
    if filter.order == Order::Topdown {
        apply_pandoc(cx, filter, doc)?;
        apply_meta(cx, filter, doc)?;
        return walk_below(cx, filter, doc);
    }
    walk_below(cx, filter, doc)?;
    apply_meta(cx, filter, doc)?;
    apply_pandoc(cx, filter, doc)
}
