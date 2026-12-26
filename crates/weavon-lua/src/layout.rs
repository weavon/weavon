//! Layout documents and the Lua layout operations.

use std::{cell::Cell, rc::Rc};

use mlua::{Lua, Table, Value};
use weavon_layout::{self as layout, Color, Doc};

use crate::construct::Call;
use crate::peek::{Cx, Peek, PeekError, mismatch};
use crate::push;
use crate::typed::{HostType, host, new_host};

const LIMIT: usize = 256 << 20;
const CONCAT_NODE_BYTES: usize = 96;

#[derive(Clone)]
struct LiveBytes {
    used: Rc<Cell<usize>>,
    limit: usize,
}

impl Default for LiveBytes {
    fn default() -> Self {
        Self {
            used: Rc::default(),
            limit: LIMIT,
        }
    }
}

enum DocKind {
    Empty,
    Leaf(Doc),
    Concat(Rc<DocNode>, Rc<DocNode>),
}

struct DocNode {
    kind: DocKind,
    is_empty: bool,
    own_bytes: usize,
    expanded_bytes: usize,
    live: LiveBytes,
    _alloc: Option<crate::tree::AstAlloc>,
}

impl Drop for DocNode {
    fn drop(&mut self) {
        self.live
            .used
            .set(self.live.used.get().saturating_sub(self.own_bytes));
        let kind = std::mem::replace(&mut self.kind, DocKind::Empty);
        if let DocKind::Concat(left, right) = kind {
            let mut stack = vec![left, right];
            while let Some(node) = stack.pop() {
                if let Ok(mut inner) = Rc::try_unwrap(node)
                    && let DocKind::Concat(l, r) =
                        std::mem::replace(&mut inner.kind, DocKind::Empty)
                {
                    stack.push(l);
                    stack.push(r);
                }
            }
        }
    }
}

impl DocNode {
    fn materialize(&self, lua: &Lua) -> Peek<Doc> {
        match &self.kind {
            DocKind::Empty => Ok(layout::empty()),
            DocKind::Leaf(doc) => {
                check_doc_budget(lua, self.expanded_bytes)?;
                Ok(doc.clone())
            }
            DocKind::Concat(..) => {
                check_doc_budget(lua, self.expanded_bytes)?;
                let mut leaves = Vec::new();
                let mut stack = vec![self];
                while let Some(node) = stack.pop() {
                    match &node.kind {
                        DocKind::Empty => {}
                        DocKind::Leaf(doc) => leaves.push(doc.clone()),
                        DocKind::Concat(left, right) => {
                            stack.push(right);
                            stack.push(left);
                        }
                    }
                }
                Ok(layout::hcat(leaves))
            }
        }
    }
}

#[derive(Clone)]
struct DocConstants {
    empty: Rc<DocNode>,
    space: Rc<DocNode>,
    cr: Rc<DocNode>,
    blankline: Rc<DocNode>,
}

impl DocConstants {
    fn new(live: &LiveBytes) -> Self {
        let constant = |doc: Doc| {
            let is_empty = doc.is_empty();
            let expanded_bytes = if is_empty { 0 } else { doc_heap_bytes(&doc) };
            let kind = if is_empty {
                DocKind::Empty
            } else {
                DocKind::Leaf(doc)
            };
            Rc::new(DocNode {
                kind,
                is_empty,
                own_bytes: 0,
                expanded_bytes,
                live: live.clone(),
                _alloc: None,
            })
        };
        Self {
            empty: constant(layout::empty()),
            space: constant(layout::space()),
            cr: constant(layout::cr()),
            blankline: constant(layout::blankline()),
        }
    }
}

pub(crate) struct LuaDoc {
    node: Rc<DocNode>,
}

impl HostType for LuaDoc {
    const NAME: &'static str = "Doc";
}

fn size_error() -> PeekError {
    PeekError::throw("layout document exceeded size limit".into())
}

fn validate_doc_arg(lua: &Lua, value: &Value) -> Peek<()> {
    if matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    ) || host::<LuaDoc>(lua, value).is_some()
    {
        Ok(())
    } else {
        Err(mismatch(lua, "Doc", value))
    }
}

fn doc_heap_bytes(doc: &Doc) -> usize {
    let est = doc.estimated_size();
    est.saturating_add(est / 2)
}

fn peek_doc_bytes(lua: &Lua, value: &Value) -> usize {
    if let Some(doc) = host::<LuaDoc>(lua, value) {
        return doc.node.expanded_bytes;
    }
    if let Value::String(s) = value {
        return s.as_bytes().len().saturating_mul(2).saturating_add(64);
    }
    64
}

fn live_bytes(lua: &Lua) -> LiveBytes {
    match lua.app_data_ref::<LiveBytes>() {
        Some(live) => live.clone(),
        None => {
            let live = LiveBytes::default();
            lua.set_app_data(live.clone());
            live
        }
    }
}

fn doc_constants(lua: &Lua) -> DocConstants {
    match lua.app_data_ref::<DocConstants>() {
        Some(constants) => constants.clone(),
        None => {
            let live = live_bytes(lua);
            let constants = DocConstants::new(&live);
            lua.set_app_data(constants.clone());
            constants
        }
    }
}

fn check_expanded_limit(lua: &Lua, expanded: usize) -> Peek<()> {
    let live = live_bytes(lua);
    if expanded > live.limit {
        return Err(size_error());
    }
    if let Some(limit) = lua
        .app_data_ref::<crate::runtime::RuntimeLimits>()
        .and_then(|limits| limits.max_memory)
        && expanded > limit
    {
        return Err(PeekError::memory("not enough memory".into()));
    }
    Ok(())
}

fn check_doc_budget(lua: &Lua, extra: usize) -> Peek<()> {
    crate::runtime::charge_host_work(lua, (extra / 4).max(1) as u64)?;
    let live = live_bytes(lua);
    if extra > live.limit {
        return Err(size_error());
    }
    let total = || live.used.get().saturating_add(extra);
    if total() > live.limit {
        lua.gc_collect()?;
        lua.gc_collect()?;
    }
    if total() > live.limit {
        return Err(size_error());
    }
    crate::tree::check_can_alloc_lua(lua, extra)
}

fn render_limit(lua: &Lua) -> usize {
    let live_limit = live_bytes(lua).limit;
    let Some(mut rem) = crate::tree::remaining_memory(lua) else {
        return live_limit;
    };
    if rem < (1 << 20) {
        let _ = lua.gc_collect();
        let _ = lua.gc_collect();
        rem = crate::tree::remaining_memory(lua).unwrap_or(live_limit);
    }
    live_limit.min(rem)
}

fn alloc_node_bytes(lua: &Lua, bytes: usize) -> Peek<(LiveBytes, Option<crate::tree::AstAlloc>)> {
    let live = live_bytes(lua);
    if bytes > live.limit {
        return Err(size_error());
    }
    let total = || live.used.get().saturating_add(bytes);
    if total() > live.limit {
        // Lua tracks the userdata allocation. It cannot see the Rust document tree.
        lua.gc_collect()?;
        lua.gc_collect()?;
    }
    let total = total();
    if total > live.limit {
        return Err(size_error());
    }
    let alloc = crate::tree::alloc_lua(lua, bytes)?;
    live.used.set(total);
    Ok((live, alloc))
}

fn leaf_node(lua: &Lua, doc: Doc) -> Peek<Rc<DocNode>> {
    if doc.is_empty() {
        return Ok(doc_constants(lua).empty);
    }
    let bytes = doc_heap_bytes(&doc);
    let (live, alloc) = alloc_node_bytes(lua, bytes)?;
    Ok(Rc::new(DocNode {
        kind: DocKind::Leaf(doc),
        is_empty: false,
        own_bytes: bytes,
        expanded_bytes: bytes,
        live,
        _alloc: alloc,
    }))
}

fn join_nodes(lua: &Lua, left: Rc<DocNode>, right: Rc<DocNode>) -> Peek<Rc<DocNode>> {
    if left.is_empty {
        return Ok(right);
    }
    if right.is_empty {
        return Ok(left);
    }
    let expanded_bytes = left.expanded_bytes.saturating_add(right.expanded_bytes);
    check_expanded_limit(lua, expanded_bytes)?;
    crate::runtime::charge_host_work(lua, 16)?;
    let (live, alloc) = alloc_node_bytes(lua, CONCAT_NODE_BYTES)?;
    Ok(Rc::new(DocNode {
        kind: DocKind::Concat(left, right),
        is_empty: false,
        own_bytes: CONCAT_NODE_BYTES,
        expanded_bytes,
        live,
        _alloc: alloc,
    }))
}

fn join_with_sep(lua: &Lua, a: Rc<DocNode>, b: Rc<DocNode>, sep: Rc<DocNode>) -> Peek<Rc<DocNode>> {
    if a.is_empty {
        return Ok(b);
    }
    if b.is_empty {
        return Ok(a);
    }
    let left = join_nodes(lua, a, sep)?;
    join_nodes(lua, left, b)
}

fn node_userdata(lua: &Lua, node: Rc<DocNode>) -> Peek<Value> {
    new_host(lua, LuaDoc { node })
}

pub(crate) fn userdata(lua: &Lua, doc: Doc) -> Peek<Value> {
    let node = leaf_node(lua, doc)?;
    node_userdata(lua, node)
}

pub(crate) fn install_constants(lua: &Lua, table: &Table) -> Peek<()> {
    let constants = doc_constants(lua);
    for (name, node) in [
        ("empty", constants.empty),
        ("space", constants.space),
        ("cr", constants.cr),
        ("blankline", constants.blankline),
    ] {
        let value = node_userdata(lua, node)?;
        crate::push::raw_set_value(table, name, value)?;
    }
    Ok(())
}

fn read_node(cx: &Cx, value: &Value) -> Peek<Rc<DocNode>> {
    if let Some(doc) = host::<LuaDoc>(cx.lua, value) {
        Ok(Rc::clone(&doc.node))
    } else if matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    ) {
        let text = cx.text(value)?;
        let bytes = text.len().saturating_mul(2).saturating_add(64);
        check_doc_budget(cx.lua, bytes)?;
        leaf_node(cx.lua, layout::literal(text))
    } else {
        Err(mismatch(cx.lua, "Doc", value))
    }
}

pub(crate) fn read(cx: &Cx, value: &Value) -> Peek<Doc> {
    if let Some(doc) = host::<LuaDoc>(cx.lua, value) {
        doc.node.materialize(cx.lua)
    } else if matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    ) {
        Ok(layout::literal(cx.text(value)?))
    } else {
        Err(mismatch(cx.lua, "Doc", value))
    }
}

/// Reads a `Doc`, a string, a number, or a list of them.
pub(crate) fn read_result(cx: &Cx, value: &Value) -> Peek<Doc> {
    if !value.is_table() {
        return read(cx, value);
    }
    let call = Call {
        cx,
        name: "",
        arguments: std::slice::from_ref(value),
    };
    let node = concat_node(&call).map_err(|error| error.pop_context().pop_context())?;
    node.materialize(cx.lua)
}

fn bounded_number(number: i64) -> usize {
    usize::try_from(number).unwrap_or(if number < 0 { 0 } else { usize::MAX })
}

fn magnitude(call: &Call, index: usize, name: &str) -> Peek<usize> {
    let value = bounded_number(call.integral(index, name)?);
    if value > LIMIT {
        return Err(size_error());
    }
    Ok(value)
}

fn color(cx: &Cx, value: &Value) -> Peek<Color> {
    let name = cx.text(value)?;
    Ok(weavon_ast::match_name! { name.as_str(),
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "white" => Color::White,
        _ => return Err(PeekError::failure(format!("Unknown color: {name}"))),
    })
}

fn with_doc<R>(
    call: &Call,
    parameter: &str,
    value: &Value,
    f: impl FnOnce(&Doc) -> Peek<R>,
) -> Peek<R> {
    if let Some(doc) = host::<LuaDoc>(call.cx.lua, value) {
        return match &doc.node.kind {
            DocKind::Empty => f(&layout::empty()),
            DocKind::Leaf(inner) => f(inner),
            DocKind::Concat(..) => {
                let owned = doc.node.materialize(call.cx.lua)?;
                f(&owned)
            }
        };
    }
    let owned = call.required(0, parameter, |v| read(call.cx, v))?;
    f(&owned)
}

fn render(call: &Call, value: &Value) -> Peek<Value> {
    call.required(0, "doc", |v| validate_doc_arg(call.cx.lua, v))?;
    let width = call
        .optional(1, "colwidth", |v| call.cx.integral(v))?
        .map(bounded_number);
    let ansi = call
        .optional(2, "style", |v| {
            let style = call.cx.text(v)?;
            match style.as_str() {
                "plain" => Ok(false),
                "ansi" => Ok(true),
                _ => Err(PeekError::failure(weavon_ast::join_text!(
                    "Unknown rendering style: ",
                    style
                ))),
            }
        })?
        .unwrap_or(false);
    with_doc(call, "doc", value, |doc| {
        let limit = render_limit(call.cx.lua);
        let text = if ansi {
            doc.render_ansi_limited(width, limit)
        } else {
            doc.render_limited_width(width, limit)
        }
        .ok_or_else(size_error)?;
        crate::runtime::charge_host_work(
            call.cx.lua,
            (text.len() as u64).saturating_mul(4).max(1),
        )?;
        push::text(call.cx.lua, &text)
    })
}

fn equal(lua: &Lua, a: &Value, b: &Value) -> Peek<bool> {
    let (Some(a), Some(b)) = (host::<LuaDoc>(lua, a), host::<LuaDoc>(lua, b)) else {
        return Ok(false);
    };
    if Rc::ptr_eq(&a.node, &b.node) {
        return Ok(true);
    }
    if a.node.is_empty || b.node.is_empty {
        return Ok(a.node.is_empty == b.node.is_empty);
    }
    match (&a.node.kind, &b.node.kind) {
        (DocKind::Leaf(da), DocKind::Leaf(db)) => Ok(da == db),
        (DocKind::Leaf(da), _) => Ok(da == &b.node.materialize(lua)?),
        (_, DocKind::Leaf(db)) => Ok(&a.node.materialize(lua)? == db),
        _ => Ok(a.node.materialize(lua)? == b.node.materialize(lua)?),
    }
}

fn concat_node(call: &Call) -> Peek<Rc<DocNode>> {
    let cx = call.cx;
    let docs = call.required(0, "docs", |v| cx.list(v, |item| read_node(cx, item)))?;
    let sep = call.optional(1, "sep", |v| read_node(cx, v))?;
    let mut acc = doc_constants(cx.lua).empty;
    for (index, doc) in docs.into_iter().enumerate() {
        if index > 0
            && let Some(sep) = &sep
        {
            acc = join_nodes(cx.lua, acc, Rc::clone(sep))?;
        }
        acc = join_nodes(cx.lua, acc, doc)?;
    }
    Ok(acc)
}

fn simple(name: &str) -> Peek<fn(Doc) -> Doc> {
    Ok(weavon_ast::match_name! { name,
        "before_non_blank" => layout::before_non_blank,
        "bold" => layout::bold,
        "italic" => layout::italic,
        "underlined" => layout::underlined,
        "strikeout" => layout::strikeout,
        "braces" => layout::braces,
        "brackets" => layout::brackets,
        "parens" => layout::parens,
        "quotes" => layout::quotes,
        "double_quotes" => layout::double_quotes,
        "chomp" => layout::chomp,
        "flush" => layout::flush,
        "nestle" => layout::nestle,
        "nowrap" => layout::nowrap,
        _ => return Err(PeekError::throw(format!("unknown layout function: {name}"))),
    })
}

fn document_text(call: &Call, parameter: &str) -> Peek<weavon_ast::Text> {
    let text = call.text(0, parameter)?;
    let bytes = text.len().saturating_mul(2).saturating_add(64);
    check_doc_budget(call.cx.lua, bytes)?;
    Ok(text)
}

fn rendered(lua: &Lua, doc: &Doc) -> Peek<String> {
    let text = doc
        .render_limited(render_limit(lua))
        .ok_or_else(size_error)?;
    crate::runtime::charge_host_work(lua, (text.len() as u64).saturating_mul(4).max(1))?;
    Ok(text)
}

pub(crate) fn call(call: &Call) -> Peek<Value> {
    let cx = call.cx;
    let text = |index, name| call.text(index, name);
    let doc = match call.name {
        "get" => return Ok(Value::Nil),
        "set" => {
            return Err(PeekError::string_error(
                "Cannot set unknown property.".into(),
            ));
        }
        "__eq" => {
            return Ok(Value::Boolean(equal(
                call.cx.lua,
                &call.argument(0),
                &call.argument(1),
            )?));
        }
        "literal" => layout::literal(document_text(call, "text")?),
        "after_break" => layout::after_break(&document_text(call, "text")?),
        "blanklines" => layout::blanklines(magnitude(call, 0, "n")?),
        "concat" => return node_userdata(cx.lua, concat_node(call)?),
        "render" => return render(call, &call.argument(0)),
        "real_length" => return Ok(Value::Integer(layout::real_length(&text(0, "str")?) as i64)),
        op @ ("__concat" | "__add" | "__div" | "__idiv") => {
            let operands = Call { name: "", ..*call };
            let a = operands.required(0, "a", |v| read_node(cx, v))?;
            let b = operands.required(1, "b", |v| read_node(cx, v))?;
            let node = weavon_ast::match_name! { op,
                "__add" => join_with_sep(cx.lua, a, b, doc_constants(cx.lua).space)?,
                "__div" => join_with_sep(cx.lua, a, b, doc_constants(cx.lua).cr)?,
                "__idiv" => join_with_sep(cx.lua, a, b, doc_constants(cx.lua).blankline)?,
                _ => join_nodes(cx.lua, a, b)?,
            };
            return node_userdata(cx.lua, node);
        }
        name => {
            let parameter = match name {
                "inside" => "contents",
                "vfill" => "border",
                _ => "doc",
            };
            if name == "vfill" {
                let border = document_text(call, parameter)?;
                return userdata(cx.lua, layout::vfill(&border));
            }
            let arg0 = call.argument(0);
            if name == "is_empty" {
                if let Some(doc) = host::<LuaDoc>(cx.lua, &arg0) {
                    return Ok(Value::Boolean(doc.node.is_empty));
                }
                let doc = call.required(0, parameter, |v| read(cx, v))?;
                return Ok(Value::Boolean(doc.is_empty()));
            }
            if weavon_ast::is_name!(
                name,
                "cblock"
                    | "lblock"
                    | "rblock"
                    | "height"
                    | "min_offset"
                    | "offset"
                    | "tostring"
                    | "update_column"
            ) {
                return with_doc(call, parameter, &arg0, |doc| {
                    weavon_ast::match_name! { name,
                        "cblock" | "lblock" | "rblock" => {
                            let width = bounded_number(call.integral(1, "width")?);
                            let limit = render_limit(cx.lua);
                            let built = match name {
                                "cblock" => layout::cblock_limited(width, doc, limit),
                                "lblock" => layout::lblock_limited(width, doc, limit),
                                _ => layout::rblock_limited(width, doc, limit),
                            }
                            .ok_or_else(size_error)?;
                            crate::runtime::charge_host_work(
                                cx.lua,
                                (built.estimated_size() as u64).max(1),
                            )?;
                            userdata(cx.lua, built)
                        },
                        "height" => {
                            Ok(Value::Integer(
                                rendered(cx.lua, doc)?.bytes().filter(|&b| b == b'\n').count() as i64 + 1,
                            ))
                        },
                        "min_offset" => Ok(Value::Integer(doc.min_offset() as i64)),
                        "offset" => Ok(Value::Integer(doc.offset() as i64)),
                        "tostring" => push::text(cx.lua, &rendered(cx.lua, doc)?),
                        "update_column" => {
                            let column = call.integral(1, "i")? as isize;
                            Ok(Value::Integer(doc.update_column_signed(column) as i64))
                        },
                        _ => unreachable!(),
                    }
                });
            }
            call.required(0, parameter, |v| validate_doc_arg(cx.lua, v))?;
            let mut extra = peek_doc_bytes(cx.lua, &arg0);
            weavon_ast::match_name! { name,
                "nest" => {
                    let ind = magnitude(call, 1, "ind")?;
                    extra = extra.saturating_add(ind);
                },
                "hang" => {
                    let ind = magnitude(call, 1, "ind")?;
                    extra = extra
                        .saturating_add(ind)
                        .saturating_add(peek_doc_bytes(cx.lua, &call.argument(2)));
                },
                "inside" => {
                    extra = extra
                        .saturating_add(peek_doc_bytes(cx.lua, &call.argument(1)))
                        .saturating_add(peek_doc_bytes(cx.lua, &call.argument(2)));
                },
                "prefixed" => {
                    extra = extra.saturating_add(peek_doc_bytes(cx.lua, &call.argument(1)));
                },
                _ => {}
            }
            check_doc_budget(cx.lua, extra)?;
            let doc = call.required(0, parameter, |v| read(cx, v))?;
            weavon_ast::match_name! { name,
                "fg" => layout::fg(call.required(1, "color", |v| color(cx, v))?, doc),
                "bg" => layout::bg(call.required(1, "color", |v| color(cx, v))?, doc),
                "hang" => layout::hang(
                    magnitude(call, 1, "ind")?,
                    call.required(2, "start", |v| read(cx, v))?,
                    doc,
                ),
                "inside" => layout::inside(
                    call.required(1, "start", |v| read(cx, v))?,
                    call.required(2, "end", |v| read(cx, v))?,
                    doc,
                ),
                "nest" => layout::nest(magnitude(call, 1, "ind")?, doc),
                "prefixed" => layout::prefixed(&text(1, "prefix")?, doc),
                _ => simple(name)?(doc),
            }
        }
    };
    userdata(cx.lua, doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concatenation_reclaims_unreachable_documents() -> mlua::Result<()> {
        let lua = Lua::new();
        lua.set_app_data(LiveBytes {
            used: Rc::default(),
            limit: 256 << 10,
        });
        crate::module::install(&lua, 128)?;
        lua.load(
            r#"
            local layout = pandoc.layout
            local acc = layout.empty
            local line = ('x'):rep(50)
            collectgarbage('stop')
            for _ = 1, 300 do
                acc = acc .. layout.literal(line)
            end
            assert(#layout.render(acc) == 15000)
            "#,
        )
        .exec()
    }

    /// I-LAYOUT-04 and I-LAYOUT-05. Expected values from `pandoc.layout` in
    /// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    #[test]
    fn columns_wrap_and_wide_blocks_have_no_padding() -> mlua::Result<()> {
        let lua = Lua::new();
        lua.set_app_data(LiveBytes {
            used: Rc::default(),
            limit: 256 << 10,
        });
        crate::module::install(&lua, 128)?;
        lua.load(
            r#"
            local L, M, N = pandoc.layout, math.maxinteger, math.mininteger
            local wide = L.lblock(L.literal(''), M)
            local two = wide .. wide .. L.literal('c')
            local cases = {
              {L.offset(wide), M},
              {L.update_column(two, 0), -1},
              {L.offset(two), 0},
              {L.min_offset(two), 0},
              {L.height(two), 1},
              {L.update_column(L.literal('abc'), M), N + 2},
              {L.update_column(L.literal('abc'), -10), -7},
              {L.update_column(L.nest(L.literal('abc'), 2), -10), 5},
              {L.offset(L.rblock(L.literal('a'), M)), M},
              {L.update_column(L.rblock(L.literal('a'), M), 0), M},
              {L.update_column(L.cblock(L.literal('ab'), M), 5), N + 4},
              {#L.render(L.rblock(L.literal('a'), 100000)), 100000},
              {L.render(L.rblock(L.literal('a'), -3)), 'a'},
            }
            for index, case in ipairs(cases) do
              assert(case[1] == case[2], index .. ': ' .. tostring(case[1]))
            end
            "#,
        )
        .exec()
    }

    /// I-LAYOUT-01 and I-LAYOUT-02. The module of
    /// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> has no `link`
    /// function and no wide context, so an ambiguous character has width 1
    /// also after East Asian text. Expected values from that module.
    #[test]
    fn the_module_has_the_functions_and_widths_of_pandoc() -> mlua::Result<()> {
        let lua = Lua::new();
        crate::module::install(&lua, 128)?;
        lua.load(
            r#"
            local L = pandoc.layout
            local names = {}
            for name in pairs(L) do names[#names + 1] = name end
            table.sort(names)
            local expected = 'after_break before_non_blank bg blankline blanklines bold braces brackets '
              .. 'cblock chomp concat cr double_quotes empty fg flush hang height inside '
              .. 'is_empty italic lblock literal min_offset nest nestle nowrap offset parens '
              .. 'prefixed quotes rblock real_length render space strikeout underlined '
              .. 'update_column vfill'
            assert(table.concat(names, ' ') == expected, table.concat(names, ' '))
            local widths = {
              ['±'] = 1, ['中±'] = 3, ['±中'] = 3, ['あ±'] = 3, ['αβγ'] = 3,
              ['中αβγ'] = 5, ['中→'] = 3, ['中①'] = 3, ['中…'] = 3, ['ｱ±'] = 2,
            }
            for text, width in pairs(widths) do
              assert(L.real_length(text) == width, text)
              assert(L.offset(L.literal(text)) == width, text)
            end
            "#,
        )
        .exec()
    }

    #[test]
    fn collection_keeps_charging_live_documents() -> mlua::Result<()> {
        let lua = Lua::new();
        lua.set_app_data(LiveBytes {
            used: Rc::default(),
            limit: 256 << 10,
        });
        crate::module::install(&lua, 128)?;
        lua.load(
            r#"
            local layout = pandoc.layout
            local live = {}
            for i = 1, 10 do
                local ok, doc = pcall(layout.nest, layout.literal('x'), 2 ^ 16)
                if not ok then
                    assert(tostring(doc):find('layout document exceeded size limit', 1, true))
                    assert(i > 1)
                    return
                end
                live[i] = doc
            end
            error('The live document limit did not reject an allocation.')
            "#,
        )
        .exec()
    }

    #[test]
    fn concatenation_scales_linearly_and_preserves_layout_semantics() -> mlua::Result<()> {
        let limits = crate::RuntimeLimits {
            max_instructions: Some(50_000_000),
            max_memory: Some(64 << 20),
        };
        let runtime = crate::LuaRuntime::with_limits(crate::Mode::Sandboxed, limits).unwrap();
        let lua = runtime.lua();
        crate::module::install(lua, 128)?;

        lua.load(
            r#"
            local L = pandoc.layout
            local acc = L.empty
            for _ = 1, 2000 do
                acc = acc .. L.literal('word') .. L.space
            end
            local rendered = L.render(acc, 80)
            assert(#rendered == 9999, 'unexpected length: ' .. #rendered)

            -- Operator and equality semantics across empty and non-empty operands.
            local a = L.literal('hello') .. L.space .. L.literal('world')
            local b = L.literal('hello') .. (L.space .. L.literal('world'))
            assert(a == b, 'concat must be associative under ==')
            assert(L.is_empty(L.empty .. L.empty))
            assert(not L.is_empty(a))
            assert(L.render(L.empty + L.literal('x')) == 'x')
            assert(L.render(L.literal('x') + L.empty) == 'x')
            assert(L.render(L.literal('a') + L.literal('b')) == 'a b')
            assert(L.render(L.literal('a') / L.literal('b')) == 'a\nb')
            assert(L.render(L.literal('a') // L.literal('b')) == 'a\n\nb')
            assert(L.render(L.concat({L.literal('a'), L.literal('b'), L.literal('c')}, L.literal(','))) == 'a,b,c')
            assert(L.offset(a) == 11)
            assert(L.min_offset(a) == 5)
            assert(L.height(L.literal('a') / L.literal('b')) == 2)
            assert(L.update_column(a, 3) == 14)
            assert(L.render(L.nest(L.literal('a') / L.literal('b'), 2)) == '  a\n  b')
            assert(L.render(L.prefixed(L.literal('a') / L.literal('b'), '> ')) == '> a\n> b')
            assert(L.render(L.cblock(a, 13)) == ' hello world')

            local deep = L.empty
            for _ = 1, 20000 do
                deep = deep .. L.literal('x')
            end
            assert(#L.render(deep) == 20000)
            deep = nil
            collectgarbage()
            "#,
        )
        .exec()?;

        let total_bytes = lua
            .app_data_ref::<crate::tree::AstMemory>()
            .unwrap()
            .total_allocated_bytes();
        assert!(
            total_bytes < (16 << 20),
            "layout concats allocated {total_bytes} bytes (quadratic growth)"
        );
        Ok(())
    }
}
