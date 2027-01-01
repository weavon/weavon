//! Zero-copy selective-conversion bridge between Rust `weavon_ast` and Node.js N-API values.
//!
//! Only AST nodes whose type name appears in the caller's `callbacks` object are converted
//! into lightweight JS objects (`{ t, c }`). All other nodes remain untouched in Rust
//! memory with zero allocation and zero JSON serialization.

use napi::bindgen_prelude::{Array, Function, Null, Object, Unknown};
use napi::{Env, Error, JsString, JsValue, Result, Status, ValueType};

use weavon::rag::DocChunk;
use weavon_ast::walk::{TryVisitorMut, WalkConfig, WalkError, try_walk_pandoc};
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColWidth, Format,
    Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Meta, MetaValue, Pandoc,
    QuoteType, Row, Table, TableBody, TableFoot, TableHead, Target, Text, drop_deep,
};
use weavon_core::shared::stringify_meta;
use weavon_core::{Diagnostic, SourceMap, SourceRange};

const MAX_DEPTH: usize = 256;
const MAX_BRIDGE_NODES: usize = 250_000;
const MAX_BRIDGE_BYTES: usize = 32 << 20;
const MAX_PREALLOC_CAPACITY: usize = 1024;
const MAX_TAG_BYTES: usize = 64;

/// Shared allocation budget enforced across all JS -> Rust AST conversions in one walk.
#[derive(Debug, Clone, Copy)]
struct BridgeBudget {
    remaining_nodes: usize,
    remaining_bytes: usize,
}

impl Default for BridgeBudget {
    fn default() -> Self {
        Self {
            remaining_nodes: MAX_BRIDGE_NODES,
            remaining_bytes: MAX_BRIDGE_BYTES,
        }
    }
}

impl BridgeBudget {
    fn new() -> Self {
        Self::default()
    }

    fn take_nodes(&mut self, count: usize) -> Result<()> {
        if count > self.remaining_nodes {
            return Err(Error::new(
                Status::InvalidArg,
                format!("AST bridge node budget exceeded (limit: {MAX_BRIDGE_NODES} nodes)"),
            ));
        }
        self.remaining_nodes -= count;
        Ok(())
    }

    fn take_node(&mut self) -> Result<()> {
        self.take_nodes(1)
    }

    fn take_bytes(&mut self, bytes: usize) -> Result<()> {
        if bytes > self.remaining_bytes {
            return Err(Error::new(
                Status::InvalidArg,
                format!("AST bridge byte budget exceeded (limit: {MAX_BRIDGE_BYTES} bytes)"),
            ));
        }
        self.remaining_bytes -= bytes;
        Ok(())
    }

    /// Rejects untrusted JS array lengths exceeding remaining node budget and clamps preallocation.
    fn check_seq_len(&self, len: usize) -> Result<usize> {
        if len > self.remaining_nodes {
            return Err(Error::new(
                Status::InvalidArg,
                format!(
                    "AST bridge node budget exceeded (array length {len} exceeds remaining budget of {} nodes)",
                    self.remaining_nodes
                ),
            ));
        }
        Ok(len.min(MAX_PREALLOC_CAPACITY))
    }
}

fn check_depth(depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(Error::new(
            Status::InvalidArg,
            format!("AST nesting exceeded maximum depth of {MAX_DEPTH}"),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Direct metadata, chunk, and diagnostic conversion (no JSON round-trip)

/// Converts Pandoc `Meta` directly into a plain JS object.
pub fn meta_to_js<'env>(env: &'env Env, meta: &Meta) -> Result<Object<'env>> {
    let mut obj = Object::new(env)?;
    for (key, value) in &meta.0 {
        set_meta_field(env, &mut obj, key.as_str(), value, 0)?;
    }
    Ok(obj)
}

fn set_meta_field<'env>(
    env: &'env Env,
    obj: &mut Object<'env>,
    key: &str,
    value: &MetaValue,
    depth: usize,
) -> Result<()> {
    check_depth(depth)?;
    match value {
        MetaValue::MetaMap(map) => {
            let mut inner = Object::new(env)?;
            for (k, v) in map {
                set_meta_field(env, &mut inner, k.as_str(), v, depth + 1)?;
            }
            obj.set(key, inner)
        }
        MetaValue::MetaList(items) => {
            let arr = meta_list_to_js(env, items, depth + 1)?;
            obj.set(key, arr)
        }
        MetaValue::MetaBool(b) => obj.set(key, *b),
        MetaValue::MetaString(s) => obj.set(key, s.as_str()),
        MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_) => {
            obj.set(key, stringify_meta(value).as_str())
        }
    }
}

fn meta_list_to_js<'env>(env: &'env Env, items: &[MetaValue], depth: usize) -> Result<Array<'env>> {
    check_depth(depth)?;
    let mut arr = env.create_array(items.len() as u32)?;
    for (idx, item) in items.iter().enumerate() {
        let i = idx as u32;
        match item {
            MetaValue::MetaMap(map) => {
                let mut inner = Object::new(env)?;
                for (k, v) in map {
                    set_meta_field(env, &mut inner, k.as_str(), v, depth + 1)?;
                }
                arr.set(i, inner)?;
            }
            MetaValue::MetaList(nested) => {
                arr.set(i, meta_list_to_js(env, nested, depth + 1)?)?;
            }
            MetaValue::MetaBool(b) => arr.set(i, *b)?,
            MetaValue::MetaString(s) => arr.set(i, s.as_str())?,
            MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_) => {
                arr.set(i, stringify_meta(item).as_str())?;
            }
        }
    }
    Ok(arr)
}

/// Converts Rust `DocChunk`s directly into a JS Array of chunk objects.
pub fn chunks_to_js<'env>(env: &'env Env, chunks: &[DocChunk]) -> Result<Array<'env>> {
    let mut out = env.create_array(chunks.len() as u32)?;
    for (idx, chunk) in chunks.iter().enumerate() {
        let mut obj = Object::new(env)?;
        obj.set("index", chunk.index as u32)?;
        obj.set(
            "heading_path",
            Array::from_ref_vec_string(env, &chunk.heading_path)?,
        )?;
        obj.set("markdown", chunk.markdown.as_str())?;
        obj.set("token_estimate", chunk.token_estimate as u32)?;
        obj.set("char_count", chunk.char_count as u32)?;
        obj.set("block_start", chunk.block_start as u32)?;
        obj.set("block_end", chunk.block_end as u32)?;
        let mut meta = Object::new(env)?;
        for (k, v) in &chunk.metadata {
            meta.set(k.as_str(), v.as_str())?;
        }
        obj.set("metadata", meta)?;
        out.set(idx as u32, obj)?;
    }
    Ok(out)
}

fn location_to_js<'env>(env: &'env Env, range: &SourceRange) -> Result<Object<'env>> {
    let mut obj = Object::new(env)?;
    obj.set("file", range.file_name.as_str())?;
    obj.set("start_line", range.start.line)?;
    obj.set("start_col", range.start.col)?;
    obj.set("end_line", range.end.line)?;
    obj.set("end_col", range.end.col)?;
    Ok(obj)
}

/// Converts Rust `Diagnostic`s directly into a JS Array of finding objects.
pub fn diagnostics_to_js<'env>(
    env: &'env Env,
    diagnostics: &[Diagnostic],
    sources: &SourceMap,
) -> Result<Array<'env>> {
    let mut out = env.create_array(diagnostics.len() as u32)?;
    for (idx, diag) in diagnostics.iter().enumerate() {
        let mut obj = Object::new(env)?;
        obj.set("code", diag.code.as_str())?;
        obj.set("severity", diag.severity.as_str())?;
        obj.set("message", diag.message.as_str())?;
        match diag.primary.and_then(|span| sources.lookup_range(span)) {
            Some(range) => obj.set("location", location_to_js(env, &range)?)?,
            None => obj.set("location", Null)?,
        }
        let mut sec = env.create_array(diag.secondary.len() as u32)?;
        for (s_idx, labeled) in diag.secondary.iter().enumerate() {
            let mut s_obj = Object::new(env)?;
            match sources.lookup_range(labeled.span) {
                Some(range) => s_obj.set("location", location_to_js(env, &range)?)?,
                None => s_obj.set("location", Null)?,
            }
            s_obj.set("label", labeled.label.as_str())?;
            sec.set(s_idx as u32, s_obj)?;
        }
        obj.set("secondary", sec)?;
        match &diag.help {
            Some(help) => obj.set("help", help.as_str())?,
            None => obj.set("help", Null)?,
        }
        match &diag.suggestion {
            Some(suggestion) => obj.set("suggestion", suggestion.as_str())?,
            None => obj.set("suggestion", Null)?,
        }
        out.set(idx as u32, obj)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Selective-conversion AST walker

const BLOCK_COUNT: usize = 14;
const INLINE_COUNT: usize = 20;

fn block_index(block: &Block) -> usize {
    match block {
        Block::Plain(_) => 0,
        Block::Para(_) => 1,
        Block::LineBlock(_) => 2,
        Block::CodeBlock(_) => 3,
        Block::RawBlock(_) => 4,
        Block::BlockQuote(_) => 5,
        Block::OrderedList(_) => 6,
        Block::BulletList(_) => 7,
        Block::DefinitionList(_) => 8,
        Block::Header(_) => 9,
        Block::HorizontalRule => 10,
        Block::Table(_) => 11,
        Block::Figure(_) => 12,
        Block::Div(_) => 13,
    }
}

fn block_index_by_name(name: &str) -> Option<usize> {
    Some(match name {
        "Plain" => 0,
        "Para" => 1,
        "LineBlock" => 2,
        "CodeBlock" => 3,
        "RawBlock" => 4,
        "BlockQuote" => 5,
        "OrderedList" => 6,
        "BulletList" => 7,
        "DefinitionList" => 8,
        "Header" => 9,
        "HorizontalRule" => 10,
        "Table" => 11,
        "Figure" => 12,
        "Div" => 13,
        _ => return None,
    })
}

fn inline_index(inline: &Inline) -> usize {
    match inline {
        Inline::Str(_) => 0,
        Inline::Emph(_) => 1,
        Inline::Underline(_) => 2,
        Inline::Strong(_) => 3,
        Inline::Strikeout(_) => 4,
        Inline::Superscript(_) => 5,
        Inline::Subscript(_) => 6,
        Inline::SmallCaps(_) => 7,
        Inline::Quoted(..) => 8,
        Inline::Cite(_) => 9,
        Inline::Code(_) => 10,
        Inline::Space => 11,
        Inline::SoftBreak => 12,
        Inline::LineBreak => 13,
        Inline::Math(..) => 14,
        Inline::RawInline(_) => 15,
        Inline::Link(_) => 16,
        Inline::Image(_) => 17,
        Inline::Note(_) => 18,
        Inline::Span(_) => 19,
    }
}

fn inline_index_by_name(name: &str) -> Option<usize> {
    Some(match name {
        "Str" => 0,
        "Emph" => 1,
        "Underline" => 2,
        "Strong" => 3,
        "Strikeout" => 4,
        "Superscript" => 5,
        "Subscript" => 6,
        "SmallCaps" => 7,
        "Quoted" => 8,
        "Cite" => 9,
        "Code" => 10,
        "Space" => 11,
        "SoftBreak" => 12,
        "LineBreak" => 13,
        "Math" => 14,
        "RawInline" => 15,
        "Link" => 16,
        "Image" => 17,
        "Note" => 18,
        "Span" => 19,
        _ => return None,
    })
}

type NodeCb<'env> = Function<'env, Object<'env>, Unknown<'env>>;

struct SelectiveJsVisitor<'env> {
    env: &'env Env,
    blocks: [Option<NodeCb<'env>>; BLOCK_COUNT],
    inlines: [Option<NodeCb<'env>>; INLINE_COUNT],
    any_block: Option<NodeCb<'env>>,
    any_inline: Option<NodeCb<'env>>,
    budget: BridgeBudget,
}

impl<'env> SelectiveJsVisitor<'env> {
    fn from_object(env: &'env Env, callbacks: &Object<'env>) -> Result<(Self, bool)> {
        let mut visitor = Self {
            env,
            blocks: std::array::from_fn(|_| None),
            inlines: std::array::from_fn(|_| None),
            any_block: None,
            any_inline: None,
            budget: BridgeBudget::new(),
        };
        let mut has_any = false;
        let keys = Object::keys(callbacks)?;
        for name in keys {
            let val: Option<Unknown<'env>> = callbacks.get(&name)?;
            let Some(val) = val else { continue };
            if matches!(val.get_type()?, ValueType::Undefined | ValueType::Null) {
                continue;
            }
            if val.get_type()? != ValueType::Function {
                return Err(Error::new(
                    Status::InvalidArg,
                    format!("callback for '{name}' must be a function."),
                ));
            }
            let cb: NodeCb<'env> = callbacks.get(&name)?.ok_or_else(|| {
                Error::new(
                    Status::InvalidArg,
                    format!("callback for '{name}' must be a function."),
                )
            })?;
            if name == "Block" || name == "block" {
                visitor.any_block = Some(cb);
                has_any = true;
            } else if name == "Inline" || name == "inline" {
                visitor.any_inline = Some(cb);
                has_any = true;
            } else if let Some(idx) = block_index_by_name(&name) {
                visitor.blocks[idx] = Some(cb);
                has_any = true;
            } else if let Some(idx) = inline_index_by_name(&name) {
                visitor.inlines[idx] = Some(cb);
                has_any = true;
            } else {
                return Err(Error::new(
                    Status::InvalidArg,
                    format!("unknown AST node type '{name}' in walk callbacks."),
                ));
            }
        }
        Ok((visitor, has_any))
    }
}

impl<'env> TryVisitorMut for SelectiveJsVisitor<'env> {
    type Error = Error;

    fn visit_block(&mut self, block: Block) -> std::result::Result<Vec<Block>, Error> {
        let cb = self.blocks[block_index(&block)]
            .as_ref()
            .or(self.any_block.as_ref());
        let Some(cb) = cb else {
            return Ok(vec![block]);
        };
        let js_node = block_to_js(self.env, &block, 0)?;
        let result = cb.call(js_node)?;
        match result.get_type()? {
            ValueType::Undefined | ValueType::Null => Ok(vec![block]),
            ValueType::Object => {
                if result.is_array()? {
                    let arr = as_array(result, "Block[]")?;
                    let len = arr.len();
                    let cap = self.budget.check_seq_len(len as usize)?;
                    let mut out = Vec::with_capacity(cap);
                    for i in 0..len {
                        let item: Unknown<'_> = arr.get(i)?.ok_or_else(|| {
                            Error::new(
                                Status::InvalidArg,
                                "missing element in returned Block array",
                            )
                        })?;
                        out.push(js_to_block(item, 0, &mut self.budget)?);
                    }
                    Ok(out)
                } else {
                    Ok(vec![js_to_block(result, 0, &mut self.budget)?])
                }
            }
            _ => Err(Error::new(
                Status::InvalidArg,
                "block callback must return undefined, null, a Block object, or an array of Block objects.",
            )),
        }
    }

    fn visit_inline(&mut self, inline: Inline) -> std::result::Result<Vec<Inline>, Error> {
        let cb = self.inlines[inline_index(&inline)]
            .as_ref()
            .or(self.any_inline.as_ref());
        let Some(cb) = cb else {
            return Ok(vec![inline]);
        };
        let js_node = inline_to_js(self.env, &inline, 0)?;
        let result = cb.call(js_node)?;
        match result.get_type()? {
            ValueType::Undefined | ValueType::Null => Ok(vec![inline]),
            ValueType::Object => {
                if result.is_array()? {
                    let arr = as_array(result, "Inline[]")?;
                    let len = arr.len();
                    let cap = self.budget.check_seq_len(len as usize)?;
                    let mut out = Vec::with_capacity(cap);
                    for i in 0..len {
                        let item: Unknown<'_> = arr.get(i)?.ok_or_else(|| {
                            Error::new(
                                Status::InvalidArg,
                                "missing element in returned Inline array",
                            )
                        })?;
                        out.push(js_to_inline(item, 0, &mut self.budget)?);
                    }
                    Ok(out)
                } else {
                    Ok(vec![js_to_inline(result, 0, &mut self.budget)?])
                }
            }
            _ => Err(Error::new(
                Status::InvalidArg,
                "inline callback must return undefined, null, an Inline object, or an array of Inline objects.",
            )),
        }
    }
}

/// Iteratively verifies that the entire walked `Pandoc` document stays within
/// `max_depth` nesting levels so repeated walks cannot push nesting past a safe
/// recursion bound.
fn check_doc_depth(doc: &Pandoc, max_depth: usize) -> bool {
    enum Item<'a> {
        Block(&'a Block, usize),
        Inline(&'a Inline, usize),
    }
    let mut stack: Vec<Item<'_>> = Vec::with_capacity(doc.blocks.len().min(1024));
    for b in &doc.blocks {
        stack.push(Item::Block(b, 1));
    }
    while let Some(item) = stack.pop() {
        match item {
            Item::Block(b, d) => {
                if d > max_depth {
                    return false;
                }
                let nd = d + 1;
                match b {
                    Block::Plain(inls) | Block::Para(inls) => {
                        for i in inls {
                            stack.push(Item::Inline(i, nd));
                        }
                    }
                    Block::LineBlock(lines) => {
                        for line in lines {
                            for i in line {
                                stack.push(Item::Inline(i, nd));
                            }
                        }
                    }
                    Block::BlockQuote(bs) => {
                        for child in bs {
                            stack.push(Item::Block(child, nd));
                        }
                    }
                    Block::OrderedList(ol) => {
                        for item_bs in &ol.1 {
                            for child in item_bs {
                                stack.push(Item::Block(child, nd));
                            }
                        }
                    }
                    Block::BulletList(items) => {
                        for item_bs in items {
                            for child in item_bs {
                                stack.push(Item::Block(child, nd));
                            }
                        }
                    }
                    Block::DefinitionList(defs) => {
                        for (term, bodies) in defs {
                            for i in term {
                                stack.push(Item::Inline(i, nd));
                            }
                            for body in bodies {
                                for child in body {
                                    stack.push(Item::Block(child, nd));
                                }
                            }
                        }
                    }
                    Block::Header(h) => {
                        for i in &h.2 {
                            stack.push(Item::Inline(i, nd));
                        }
                    }
                    Block::Figure(f) => {
                        if let Some(short) = &f.1.short {
                            for i in short {
                                stack.push(Item::Inline(i, nd));
                            }
                        }
                        for child in &f.1.long {
                            stack.push(Item::Block(child, nd));
                        }
                        for child in &f.2 {
                            stack.push(Item::Block(child, nd));
                        }
                    }
                    Block::Div(div) => {
                        for child in &div.1 {
                            stack.push(Item::Block(child, nd));
                        }
                    }
                    Block::Table(t) => {
                        if let Some(short) = &t.caption.short {
                            for i in short {
                                stack.push(Item::Inline(i, nd));
                            }
                        }
                        for child in &t.caption.long {
                            stack.push(Item::Block(child, nd));
                        }
                        for row in &t.head.rows {
                            for cell in &row.cells {
                                for child in &cell.content {
                                    stack.push(Item::Block(child, nd));
                                }
                            }
                        }
                        for body in &t.bodies {
                            for row in body.head.iter().chain(body.body.iter()) {
                                for cell in &row.cells {
                                    for child in &cell.content {
                                        stack.push(Item::Block(child, nd));
                                    }
                                }
                            }
                        }
                        for row in &t.foot.rows {
                            for cell in &row.cells {
                                for child in &cell.content {
                                    stack.push(Item::Block(child, nd));
                                }
                            }
                        }
                    }
                    Block::CodeBlock(_) | Block::RawBlock(_) | Block::HorizontalRule => {}
                }
            }
            Item::Inline(i, d) => {
                if d > max_depth {
                    return false;
                }
                let nd = d + 1;
                match i {
                    Inline::Emph(inls)
                    | Inline::Underline(inls)
                    | Inline::Strong(inls)
                    | Inline::Strikeout(inls)
                    | Inline::Superscript(inls)
                    | Inline::Subscript(inls)
                    | Inline::SmallCaps(inls)
                    | Inline::Quoted(_, inls) => {
                        for child in inls {
                            stack.push(Item::Inline(child, nd));
                        }
                    }
                    Inline::Cite(c) => {
                        for cit in &c.0 {
                            for child in cit.prefix.iter().chain(cit.suffix.iter()) {
                                stack.push(Item::Inline(child, nd));
                            }
                        }
                        for child in &c.1 {
                            stack.push(Item::Inline(child, nd));
                        }
                    }
                    Inline::Link(l) | Inline::Image(l) => {
                        for child in &l.1 {
                            stack.push(Item::Inline(child, nd));
                        }
                    }
                    Inline::Note(bs) => {
                        for child in bs {
                            stack.push(Item::Block(child, nd));
                        }
                    }
                    Inline::Span(s) => {
                        for child in &s.1 {
                            stack.push(Item::Inline(child, nd));
                        }
                    }
                    Inline::Str(_)
                    | Inline::Code(_)
                    | Inline::Space
                    | Inline::SoftBreak
                    | Inline::LineBreak
                    | Inline::Math(_, _)
                    | Inline::RawInline(_) => {}
                }
            }
        }
    }
    true
}

/// Walks a cloned working copy of a Rust `Pandoc` document in-process, converting ONLY nodes
/// matching `callbacks`. Returns `Ok(Some(updated))` when mutations may have been applied, or
/// `Ok(None)` if `callbacks` had no handlers. On any error, the working copy is dropped cleanly
/// so the caller's original document stays untouched.
pub fn walk_document_js<'env>(
    env: &'env Env,
    doc: &Pandoc,
    callbacks: &Object<'env>,
) -> Result<Option<Pandoc>> {
    let (mut visitor, has_any) = SelectiveJsVisitor::from_object(env, callbacks)?;
    if !has_any {
        return Ok(None);
    }
    let mut working = doc.clone();
    match try_walk_pandoc(&mut working, &mut visitor, WalkConfig::default()) {
        Ok(()) => {
            if !check_doc_depth(&working, MAX_DEPTH) {
                drop_deep(working);
                return Err(Error::new(
                    Status::InvalidArg,
                    format!("walked document exceeds maximum nesting depth of {MAX_DEPTH}"),
                ));
            }
            Ok(Some(working))
        }
        Err(WalkError::Visitor(err)) => {
            drop_deep(working);
            Err(err)
        }
        Err(WalkError::StepLimitExceeded { limit }) => {
            drop_deep(working);
            Err(Error::new(
                Status::InvalidArg,
                format!("walk exceeded step limit of {limit}"),
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// Direct Rust AST -> JS Object/Array conversion (NO JSON!)

fn tagged<'env>(env: &'env Env, tag: &str) -> Result<Object<'env>> {
    let mut obj = Object::new(env)?;
    obj.set("t", tag)?;
    Ok(obj)
}

fn tagged_c<'env, V: napi::bindgen_prelude::ToNapiValue>(
    env: &'env Env,
    tag: &str,
    content: V,
) -> Result<Object<'env>> {
    let mut obj = Object::new(env)?;
    obj.set("t", tag)?;
    obj.set("c", content)?;
    Ok(obj)
}

fn attr_to_js<'env>(env: &'env Env, attr: &Attr) -> Result<Array<'env>> {
    let mut classes = env.create_array(attr.classes.len() as u32)?;
    for (i, cls) in attr.classes.iter().enumerate() {
        classes.set(i as u32, cls.as_str())?;
    }
    let mut kvs = env.create_array(attr.attributes.len() as u32)?;
    for (i, (k, v)) in attr.attributes.iter().enumerate() {
        let mut pair = env.create_array(2)?;
        pair.set(0, k.as_str())?;
        pair.set(1, v.as_str())?;
        kvs.set(i as u32, pair)?;
    }
    let mut out = env.create_array(3)?;
    out.set(0, attr.id.as_str())?;
    out.set(1, classes)?;
    out.set(2, kvs)?;
    Ok(out)
}

fn target_to_js<'env>(env: &'env Env, target: &Target) -> Result<Array<'env>> {
    let mut out = env.create_array(2)?;
    out.set(0, target.url.as_str())?;
    out.set(1, target.title.as_str())?;
    Ok(out)
}

fn inlines_to_js<'env>(env: &'env Env, inlines: &[Inline], depth: usize) -> Result<Array<'env>> {
    check_depth(depth)?;
    let mut arr = env.create_array(inlines.len() as u32)?;
    for (i, inline) in inlines.iter().enumerate() {
        arr.set(i as u32, inline_to_js(env, inline, depth + 1)?)?;
    }
    Ok(arr)
}

fn blocks_to_js<'env>(env: &'env Env, blocks: &[Block], depth: usize) -> Result<Array<'env>> {
    check_depth(depth)?;
    let mut arr = env.create_array(blocks.len() as u32)?;
    for (i, block) in blocks.iter().enumerate() {
        arr.set(i as u32, block_to_js(env, block, depth + 1)?)?;
    }
    Ok(arr)
}

fn citation_to_js<'env>(env: &'env Env, c: &Citation, depth: usize) -> Result<Object<'env>> {
    let mut obj = Object::new(env)?;
    obj.set("citationId", c.id.as_str())?;
    obj.set("citationPrefix", inlines_to_js(env, &c.prefix, depth + 1)?)?;
    obj.set("citationSuffix", inlines_to_js(env, &c.suffix, depth + 1)?)?;
    let mode = match c.mode {
        CitationMode::AuthorInText => "AuthorInText",
        CitationMode::SuppressAuthor => "SuppressAuthor",
        CitationMode::NormalCitation => "NormalCitation",
    };
    obj.set("citationMode", tagged(env, mode)?)?;
    obj.set("citationNoteNum", c.note_num)?;
    obj.set("citationHash", c.hash)?;
    Ok(obj)
}

fn list_attr_to_js<'env>(env: &'env Env, la: &ListAttributes) -> Result<Array<'env>> {
    let style = match la.style {
        ListNumberStyle::DefaultStyle => "DefaultStyle",
        ListNumberStyle::Example => "Example",
        ListNumberStyle::Decimal => "Decimal",
        ListNumberStyle::LowerRoman => "LowerRoman",
        ListNumberStyle::UpperRoman => "UpperRoman",
        ListNumberStyle::LowerAlpha => "LowerAlpha",
        ListNumberStyle::UpperAlpha => "UpperAlpha",
    };
    let delim = match la.delim {
        ListNumberDelim::DefaultDelim => "DefaultDelim",
        ListNumberDelim::Period => "Period",
        ListNumberDelim::OneParen => "OneParen",
        ListNumberDelim::TwoParens => "TwoParens",
    };
    let mut out = env.create_array(3)?;
    out.set(0, la.start)?;
    out.set(1, tagged(env, style)?)?;
    out.set(2, tagged(env, delim)?)?;
    Ok(out)
}

fn alignment_to_js<'env>(env: &'env Env, align: Alignment) -> Result<Object<'env>> {
    tagged(
        env,
        match align {
            Alignment::AlignLeft => "AlignLeft",
            Alignment::AlignRight => "AlignRight",
            Alignment::AlignCenter => "AlignCenter",
            Alignment::AlignDefault => "AlignDefault",
        },
    )
}

fn col_width_to_js<'env>(env: &'env Env, width: ColWidth) -> Result<Object<'env>> {
    match width {
        ColWidth::ColWidth(f) => tagged_c(env, "ColWidth", f),
        ColWidth::ColWidthDefault => tagged(env, "ColWidthDefault"),
    }
}

fn caption_to_js<'env>(env: &'env Env, caption: &Caption, depth: usize) -> Result<Array<'env>> {
    let mut out = env.create_array(2)?;
    match &caption.short {
        Some(short) => out.set(0, inlines_to_js(env, short, depth + 1)?)?,
        None => out.set(0, Null)?,
    }
    out.set(1, blocks_to_js(env, &caption.long, depth + 1)?)?;
    Ok(out)
}

fn rows_to_js<'env>(env: &'env Env, rows: &[Row], depth: usize) -> Result<Array<'env>> {
    let mut arr = env.create_array(rows.len() as u32)?;
    for (r_idx, row) in rows.iter().enumerate() {
        let mut cells = env.create_array(row.cells.len() as u32)?;
        for (c_idx, cell) in row.cells.iter().enumerate() {
            let mut c = env.create_array(5)?;
            c.set(0, attr_to_js(env, &cell.attr)?)?;
            c.set(1, alignment_to_js(env, cell.align)?)?;
            c.set(2, cell.row_span)?;
            c.set(3, cell.col_span)?;
            c.set(4, blocks_to_js(env, &cell.content, depth + 1)?)?;
            cells.set(c_idx as u32, c)?;
        }
        let mut r = env.create_array(2)?;
        r.set(0, attr_to_js(env, &row.attr)?)?;
        r.set(1, cells)?;
        arr.set(r_idx as u32, r)?;
    }
    Ok(arr)
}

fn inline_to_js<'env>(env: &'env Env, inline: &Inline, depth: usize) -> Result<Object<'env>> {
    check_depth(depth)?;
    match inline {
        Inline::Str(s) => tagged_c(env, "Str", s.as_str()),
        Inline::Emph(v) => tagged_c(env, "Emph", inlines_to_js(env, v, depth + 1)?),
        Inline::Underline(v) => tagged_c(env, "Underline", inlines_to_js(env, v, depth + 1)?),
        Inline::Strong(v) => tagged_c(env, "Strong", inlines_to_js(env, v, depth + 1)?),
        Inline::Strikeout(v) => tagged_c(env, "Strikeout", inlines_to_js(env, v, depth + 1)?),
        Inline::Superscript(v) => tagged_c(env, "Superscript", inlines_to_js(env, v, depth + 1)?),
        Inline::Subscript(v) => tagged_c(env, "Subscript", inlines_to_js(env, v, depth + 1)?),
        Inline::SmallCaps(v) => tagged_c(env, "SmallCaps", inlines_to_js(env, v, depth + 1)?),
        Inline::Quoted(q, v) => {
            let mut c = env.create_array(2)?;
            let qt = match q {
                QuoteType::SingleQuote => "SingleQuote",
                QuoteType::DoubleQuote => "DoubleQuote",
            };
            c.set(0, tagged(env, qt)?)?;
            c.set(1, inlines_to_js(env, v, depth + 1)?)?;
            tagged_c(env, "Quoted", c)
        }
        Inline::Cite(b) => {
            let mut cits = env.create_array(b.0.len() as u32)?;
            for (i, cit) in b.0.iter().enumerate() {
                cits.set(i as u32, citation_to_js(env, cit, depth + 1)?)?;
            }
            let mut c = env.create_array(2)?;
            c.set(0, cits)?;
            c.set(1, inlines_to_js(env, &b.1, depth + 1)?)?;
            tagged_c(env, "Cite", c)
        }
        Inline::Code(b) => {
            let mut c = env.create_array(2)?;
            c.set(0, attr_to_js(env, &b.0)?)?;
            c.set(1, b.1.as_str())?;
            tagged_c(env, "Code", c)
        }
        Inline::Space => tagged(env, "Space"),
        Inline::SoftBreak => tagged(env, "SoftBreak"),
        Inline::LineBreak => tagged(env, "LineBreak"),
        Inline::Math(mt, s) => {
            let mut c = env.create_array(2)?;
            let mt_str = match mt {
                MathType::DisplayMath => "DisplayMath",
                MathType::InlineMath => "InlineMath",
            };
            c.set(0, tagged(env, mt_str)?)?;
            c.set(1, s.as_str())?;
            tagged_c(env, "Math", c)
        }
        Inline::RawInline(b) => {
            let mut c = env.create_array(2)?;
            c.set(0, b.0.as_str())?;
            c.set(1, b.1.as_str())?;
            tagged_c(env, "RawInline", c)
        }
        Inline::Link(b) => {
            let mut c = env.create_array(3)?;
            c.set(0, attr_to_js(env, &b.0)?)?;
            c.set(1, inlines_to_js(env, &b.1, depth + 1)?)?;
            c.set(2, target_to_js(env, &b.2)?)?;
            tagged_c(env, "Link", c)
        }
        Inline::Image(b) => {
            let mut c = env.create_array(3)?;
            c.set(0, attr_to_js(env, &b.0)?)?;
            c.set(1, inlines_to_js(env, &b.1, depth + 1)?)?;
            c.set(2, target_to_js(env, &b.2)?)?;
            tagged_c(env, "Image", c)
        }
        Inline::Note(blocks) => tagged_c(env, "Note", blocks_to_js(env, blocks, depth + 1)?),
        Inline::Span(b) => {
            let mut c = env.create_array(2)?;
            c.set(0, attr_to_js(env, &b.0)?)?;
            c.set(1, inlines_to_js(env, &b.1, depth + 1)?)?;
            tagged_c(env, "Span", c)
        }
    }
}

fn block_to_js<'env>(env: &'env Env, block: &Block, depth: usize) -> Result<Object<'env>> {
    check_depth(depth)?;
    match block {
        Block::Plain(v) => tagged_c(env, "Plain", inlines_to_js(env, v, depth + 1)?),
        Block::Para(v) => tagged_c(env, "Para", inlines_to_js(env, v, depth + 1)?),
        Block::LineBlock(lines) => {
            let mut out = env.create_array(lines.len() as u32)?;
            for (i, line) in lines.iter().enumerate() {
                out.set(i as u32, inlines_to_js(env, line, depth + 1)?)?;
            }
            tagged_c(env, "LineBlock", out)
        }
        Block::CodeBlock(b) => {
            let mut c = env.create_array(2)?;
            c.set(0, attr_to_js(env, &b.0)?)?;
            c.set(1, b.1.as_str())?;
            tagged_c(env, "CodeBlock", c)
        }
        Block::RawBlock(b) => {
            let mut c = env.create_array(2)?;
            c.set(0, b.0.as_str())?;
            c.set(1, b.1.as_str())?;
            tagged_c(env, "RawBlock", c)
        }
        Block::BlockQuote(blocks) => {
            tagged_c(env, "BlockQuote", blocks_to_js(env, blocks, depth + 1)?)
        }
        Block::OrderedList(b) => {
            let mut items = env.create_array(b.1.len() as u32)?;
            for (i, item) in b.1.iter().enumerate() {
                items.set(i as u32, blocks_to_js(env, item, depth + 1)?)?;
            }
            let mut c = env.create_array(2)?;
            c.set(0, list_attr_to_js(env, &b.0)?)?;
            c.set(1, items)?;
            tagged_c(env, "OrderedList", c)
        }
        Block::BulletList(items) => {
            let mut out = env.create_array(items.len() as u32)?;
            for (i, item) in items.iter().enumerate() {
                out.set(i as u32, blocks_to_js(env, item, depth + 1)?)?;
            }
            tagged_c(env, "BulletList", out)
        }
        Block::DefinitionList(entries) => {
            let mut out = env.create_array(entries.len() as u32)?;
            for (i, (term, defs)) in entries.iter().enumerate() {
                let mut js_defs = env.create_array(defs.len() as u32)?;
                for (j, def) in defs.iter().enumerate() {
                    js_defs.set(j as u32, blocks_to_js(env, def, depth + 1)?)?;
                }
                let mut pair = env.create_array(2)?;
                pair.set(0, inlines_to_js(env, term, depth + 1)?)?;
                pair.set(1, js_defs)?;
                out.set(i as u32, pair)?;
            }
            tagged_c(env, "DefinitionList", out)
        }
        Block::Header(b) => {
            let mut c = env.create_array(3)?;
            c.set(0, b.0)?;
            c.set(1, attr_to_js(env, &b.1)?)?;
            c.set(2, inlines_to_js(env, &b.2, depth + 1)?)?;
            tagged_c(env, "Header", c)
        }
        Block::HorizontalRule => tagged(env, "HorizontalRule"),
        Block::Table(table) => {
            let mut specs = env.create_array(table.col_specs.len() as u32)?;
            for (i, spec) in table.col_specs.iter().enumerate() {
                let mut pair = env.create_array(2)?;
                pair.set(0, alignment_to_js(env, spec.align)?)?;
                pair.set(1, col_width_to_js(env, spec.width)?)?;
                specs.set(i as u32, pair)?;
            }
            let mut head = env.create_array(2)?;
            head.set(0, attr_to_js(env, &table.head.attr)?)?;
            head.set(1, rows_to_js(env, &table.head.rows, depth + 1)?)?;

            let mut bodies = env.create_array(table.bodies.len() as u32)?;
            for (i, body) in table.bodies.iter().enumerate() {
                let mut b_arr = env.create_array(4)?;
                b_arr.set(0, attr_to_js(env, &body.attr)?)?;
                b_arr.set(1, body.row_head_columns)?;
                b_arr.set(2, rows_to_js(env, &body.head, depth + 1)?)?;
                b_arr.set(3, rows_to_js(env, &body.body, depth + 1)?)?;
                bodies.set(i as u32, b_arr)?;
            }
            let mut foot = env.create_array(2)?;
            foot.set(0, attr_to_js(env, &table.foot.attr)?)?;
            foot.set(1, rows_to_js(env, &table.foot.rows, depth + 1)?)?;

            let mut c = env.create_array(6)?;
            c.set(0, attr_to_js(env, &table.attr)?)?;
            c.set(1, caption_to_js(env, &table.caption, depth + 1)?)?;
            c.set(2, specs)?;
            c.set(3, head)?;
            c.set(4, bodies)?;
            c.set(5, foot)?;
            tagged_c(env, "Table", c)
        }
        Block::Figure(b) => {
            let mut c = env.create_array(3)?;
            c.set(0, attr_to_js(env, &b.0)?)?;
            c.set(1, caption_to_js(env, &b.1, depth + 1)?)?;
            c.set(2, blocks_to_js(env, &b.2, depth + 1)?)?;
            tagged_c(env, "Figure", c)
        }
        Block::Div(b) => {
            let mut c = env.create_array(2)?;
            c.set(0, attr_to_js(env, &b.0)?)?;
            c.set(1, blocks_to_js(env, &b.1, depth + 1)?)?;
            tagged_c(env, "Div", c)
        }
    }
}

// ---------------------------------------------------------------------------
// Direct JS Object/Array -> Rust AST conversion (NO JSON!)

fn as_object<'env>(val: Unknown<'env>, what: &str) -> Result<Object<'env>> {
    if val.get_type()? != ValueType::Object || val.is_array()? {
        return Err(Error::new(
            Status::InvalidArg,
            format!("expected an object for {what}"),
        ));
    }
    // SAFETY: `val` was verified to be a non-array JS Object.
    unsafe { val.cast::<Object<'env>>() }
}

fn as_array<'env>(val: Unknown<'env>, what: &str) -> Result<Array<'env>> {
    if !val.is_array()? {
        return Err(Error::new(
            Status::InvalidArg,
            format!("expected an array for {what}"),
        ));
    }
    // SAFETY: `val` was verified to be a JS Array via `is_array()`.
    unsafe { val.cast::<Array<'env>>() }
}

fn js_to_string_budgeted(
    val: Unknown<'_>,
    what: &str,
    budget: &mut BridgeBudget,
) -> Result<String> {
    if val.get_type()? != ValueType::String {
        return Err(Error::new(
            Status::InvalidArg,
            format!("expected a string for {what}"),
        ));
    }
    // SAFETY: `val` was verified to have ValueType::String.
    let js_str = unsafe { val.cast::<JsString<'_>>()? };
    let utf8_len = js_str.utf8_len()?;
    budget.take_bytes(utf8_len)?;
    js_str.into_utf8()?.into_owned()
}

fn js_to_text(val: Unknown<'_>, what: &str, budget: &mut BridgeBudget) -> Result<Text> {
    Ok(Text::from(js_to_string_budgeted(val, what, budget)?))
}

fn js_to_tag_string(val: Unknown<'_>, what: &str) -> Result<String> {
    if val.get_type()? != ValueType::String {
        return Err(Error::new(
            Status::InvalidArg,
            format!("expected a string for {what}"),
        ));
    }
    // SAFETY: `val` was verified to have ValueType::String.
    let js_str = unsafe { val.cast::<JsString<'_>>()? };
    let utf8_len = js_str.utf8_len()?;
    if utf8_len > MAX_TAG_BYTES {
        return Err(Error::new(
            Status::InvalidArg,
            format!("{what} exceeds maximum tag length of {MAX_TAG_BYTES} bytes."),
        ));
    }
    js_str.into_utf8()?.into_owned()
}

fn as_f64(val: Unknown<'_>, what: &str) -> Result<f64> {
    if val.get_type()? != ValueType::Number {
        return Err(Error::new(
            Status::InvalidArg,
            format!("expected a number for {what}"),
        ));
    }
    // SAFETY: `val` was verified to have ValueType::Number.
    unsafe { val.cast::<f64>() }
}

fn arr_req<T: napi::bindgen_prelude::FromNapiValue>(
    arr: &Array<'_>,
    idx: u32,
    what: &str,
) -> Result<T> {
    arr.get::<T>(idx)?
        .ok_or_else(|| Error::new(Status::InvalidArg, format!("missing index {idx} in {what}")))
}

fn arr_req_text(arr: &Array<'_>, idx: u32, what: &str, budget: &mut BridgeBudget) -> Result<Text> {
    let val: Unknown<'_> = arr_req(arr, idx, what)?;
    js_to_text(val, what, budget)
}

fn extract_tag_and_content<'env>(val: Unknown<'env>) -> Result<(String, Option<Unknown<'env>>)> {
    let obj = as_object(val, "AST node")?;
    let tag_val: Unknown<'_> = obj
        .get("t")?
        .ok_or_else(|| Error::new(Status::InvalidArg, "AST node must have a string 't' field."))?;
    let tag = js_to_tag_string(tag_val, "AST node 't'")?;
    let content: Option<Unknown<'env>> = obj.get("c")?;
    Ok((tag, content))
}

fn require_content<'env>(tag: &str, content: Option<Unknown<'env>>) -> Result<Unknown<'env>> {
    content.ok_or_else(|| {
        Error::new(
            Status::InvalidArg,
            format!("AST node '{tag}' requires a 'c' field."),
        )
    })
}

fn extract_enum_tag(val: Unknown<'_>, what: &str) -> Result<String> {
    if val.get_type()? == ValueType::String {
        return js_to_tag_string(val, what);
    }
    let obj = as_object(val, what)?;
    let tag_val: Unknown<'_> = obj.get("t")?.ok_or_else(|| {
        Error::new(
            Status::InvalidArg,
            format!("expected tagged object for {what}"),
        )
    })?;
    js_to_tag_string(tag_val, what)
}

fn js_to_attr(val: Unknown<'_>, budget: &mut BridgeBudget) -> Result<Attr> {
    let arr = as_array(val, "Attr")?;
    if arr.len() != 3 {
        return Err(Error::new(
            Status::InvalidArg,
            "Attr must have 3 elements [id, classes, kvs].",
        ));
    }
    let id = arr_req_text(&arr, 0, "Attr.id", budget)?;
    let classes_arr = as_array(
        arr_req::<Unknown<'_>>(&arr, 1, "Attr.classes")?,
        "Attr.classes",
    )?;
    let classes_cap = budget.check_seq_len(classes_arr.len() as usize)?;
    let mut classes = Vec::with_capacity(classes_cap);
    for i in 0..classes_arr.len() {
        budget.take_node()?;
        classes.push(arr_req_text(&classes_arr, i, "Attr class", budget)?);
    }
    let kvs_arr = as_array(
        arr_req::<Unknown<'_>>(&arr, 2, "Attr.attributes")?,
        "Attr.attributes",
    )?;
    let kvs_cap = budget.check_seq_len(kvs_arr.len() as usize)?;
    let mut attributes = Vec::with_capacity(kvs_cap);
    for i in 0..kvs_arr.len() {
        budget.take_node()?;
        let pair = as_array(
            arr_req::<Unknown<'_>>(&kvs_arr, i, "Attr pair")?,
            "Attr pair",
        )?;
        if pair.len() != 2 {
            return Err(Error::new(
                Status::InvalidArg,
                "Attr pair must have 2 elements [key, value].",
            ));
        }
        attributes.push((
            arr_req_text(&pair, 0, "attr key", budget)?,
            arr_req_text(&pair, 1, "attr value", budget)?,
        ));
    }
    Ok(Attr {
        id,
        classes,
        attributes,
    })
}

fn js_to_target(val: Unknown<'_>, budget: &mut BridgeBudget) -> Result<Target> {
    let arr = as_array(val, "Target")?;
    if arr.len() != 2 {
        return Err(Error::new(
            Status::InvalidArg,
            "Target must have 2 elements [url, title].",
        ));
    }
    Ok(Target {
        url: arr_req_text(&arr, 0, "Target.url", budget)?,
        title: arr_req_text(&arr, 1, "Target.title", budget)?,
    })
}

fn js_to_inlines(val: Unknown<'_>, depth: usize, budget: &mut BridgeBudget) -> Result<Vec<Inline>> {
    check_depth(depth)?;
    let arr = as_array(val, "Inline[]")?;
    let cap = budget.check_seq_len(arr.len() as usize)?;
    let mut out = Vec::with_capacity(cap);
    for i in 0..arr.len() {
        out.push(js_to_inline(
            arr_req(&arr, i, "Inline[]")?,
            depth + 1,
            budget,
        )?);
    }
    Ok(out)
}

fn js_to_blocks(val: Unknown<'_>, depth: usize, budget: &mut BridgeBudget) -> Result<Vec<Block>> {
    check_depth(depth)?;
    let arr = as_array(val, "Block[]")?;
    let cap = budget.check_seq_len(arr.len() as usize)?;
    let mut out = Vec::with_capacity(cap);
    for i in 0..arr.len() {
        out.push(js_to_block(
            arr_req(&arr, i, "Block[]")?,
            depth + 1,
            budget,
        )?);
    }
    Ok(out)
}

fn js_to_citation(val: Unknown<'_>, depth: usize, budget: &mut BridgeBudget) -> Result<Citation> {
    budget.take_node()?;
    let obj = as_object(val, "Citation")?;
    let id_val: Unknown<'_> = obj
        .get("citationId")?
        .ok_or_else(|| Error::new(Status::InvalidArg, "Citation missing citationId"))?;
    let id = js_to_text(id_val, "citationId", budget)?;
    let prefix = js_to_inlines(
        obj.get::<Unknown<'_>>("citationPrefix")?
            .ok_or_else(|| Error::new(Status::InvalidArg, "Citation missing citationPrefix"))?,
        depth + 1,
        budget,
    )?;
    let suffix = js_to_inlines(
        obj.get::<Unknown<'_>>("citationSuffix")?
            .ok_or_else(|| Error::new(Status::InvalidArg, "Citation missing citationSuffix"))?,
        depth + 1,
        budget,
    )?;
    let mode_val = obj
        .get::<Unknown<'_>>("citationMode")?
        .ok_or_else(|| Error::new(Status::InvalidArg, "Citation missing citationMode"))?;
    let mode = match extract_enum_tag(mode_val, "CitationMode")?.as_str() {
        "AuthorInText" => CitationMode::AuthorInText,
        "SuppressAuthor" => CitationMode::SuppressAuthor,
        "NormalCitation" => CitationMode::NormalCitation,
        other => {
            return Err(Error::new(
                Status::InvalidArg,
                format!("unknown CitationMode '{other}'"),
            ));
        }
    };
    let note_num = obj.get::<i64>("citationNoteNum")?.unwrap_or(0);
    let hash = obj.get::<i64>("citationHash")?.unwrap_or(0);
    Ok(Citation {
        id,
        prefix,
        suffix,
        mode,
        note_num,
        hash,
    })
}

fn js_to_list_attr(val: Unknown<'_>) -> Result<ListAttributes> {
    let arr = as_array(val, "ListAttributes")?;
    if arr.len() != 3 {
        return Err(Error::new(
            Status::InvalidArg,
            "ListAttributes must have 3 elements.",
        ));
    }
    let start = arr_req::<i64>(&arr, 0, "ListAttributes.start")?;
    let style =
        match extract_enum_tag(arr_req(&arr, 1, "ListNumberStyle")?, "ListNumberStyle")?.as_str() {
            "DefaultStyle" => ListNumberStyle::DefaultStyle,
            "Example" => ListNumberStyle::Example,
            "Decimal" => ListNumberStyle::Decimal,
            "LowerRoman" => ListNumberStyle::LowerRoman,
            "UpperRoman" => ListNumberStyle::UpperRoman,
            "LowerAlpha" => ListNumberStyle::LowerAlpha,
            "UpperAlpha" => ListNumberStyle::UpperAlpha,
            other => {
                return Err(Error::new(
                    Status::InvalidArg,
                    format!("unknown ListNumberStyle '{other}'"),
                ));
            }
        };
    let delim =
        match extract_enum_tag(arr_req(&arr, 2, "ListNumberDelim")?, "ListNumberDelim")?.as_str() {
            "DefaultDelim" => ListNumberDelim::DefaultDelim,
            "Period" => ListNumberDelim::Period,
            "OneParen" => ListNumberDelim::OneParen,
            "TwoParens" => ListNumberDelim::TwoParens,
            other => {
                return Err(Error::new(
                    Status::InvalidArg,
                    format!("unknown ListNumberDelim '{other}'"),
                ));
            }
        };
    Ok(ListAttributes {
        start,
        style,
        delim,
    })
}

fn js_to_alignment(val: Unknown<'_>) -> Result<Alignment> {
    match extract_enum_tag(val, "Alignment")?.as_str() {
        "AlignLeft" => Ok(Alignment::AlignLeft),
        "AlignRight" => Ok(Alignment::AlignRight),
        "AlignCenter" => Ok(Alignment::AlignCenter),
        "AlignDefault" => Ok(Alignment::AlignDefault),
        other => Err(Error::new(
            Status::InvalidArg,
            format!("unknown Alignment '{other}'"),
        )),
    }
}

fn js_to_col_width(val: Unknown<'_>) -> Result<ColWidth> {
    let (tag, content) = extract_tag_and_content(val)?;
    match tag.as_str() {
        "ColWidthDefault" => Ok(ColWidth::ColWidthDefault),
        "ColWidth" => Ok(ColWidth::ColWidth(as_f64(
            require_content("ColWidth", content)?,
            "ColWidth",
        )?)),
        other => Err(Error::new(
            Status::InvalidArg,
            format!("unknown ColWidth '{other}'"),
        )),
    }
}

fn js_to_caption(val: Unknown<'_>, depth: usize, budget: &mut BridgeBudget) -> Result<Caption> {
    let arr = as_array(val, "Caption")?;
    if arr.len() != 2 {
        return Err(Error::new(
            Status::InvalidArg,
            "Caption must have 2 elements.",
        ));
    }
    let short_val: Unknown<'_> = arr_req(&arr, 0, "Caption.short")?;
    let short = if matches!(
        short_val.get_type()?,
        ValueType::Null | ValueType::Undefined
    ) {
        None
    } else {
        Some(js_to_inlines(short_val, depth + 1, budget)?)
    };
    let long = js_to_blocks(arr_req(&arr, 1, "Caption.long")?, depth + 1, budget)?;
    Ok(Caption { short, long })
}

fn js_to_rows(val: Unknown<'_>, depth: usize, budget: &mut BridgeBudget) -> Result<Vec<Row>> {
    let arr = as_array(val, "Row[]")?;
    let rows_cap = budget.check_seq_len(arr.len() as usize)?;
    let mut rows = Vec::with_capacity(rows_cap);
    for i in 0..arr.len() {
        budget.take_node()?;
        let row = as_array(arr_req(&arr, i, "Row")?, "Row")?;
        if row.len() != 2 {
            return Err(Error::new(Status::InvalidArg, "Row must have 2 elements."));
        }
        let attr = js_to_attr(arr_req(&row, 0, "Row.attr")?, budget)?;
        let cells_arr = as_array(arr_req(&row, 1, "Row.cells")?, "Row.cells")?;
        let cells_cap = budget.check_seq_len(cells_arr.len() as usize)?;
        let mut cells = Vec::with_capacity(cells_cap);
        for j in 0..cells_arr.len() {
            budget.take_node()?;
            let c = as_array(arr_req(&cells_arr, j, "Cell")?, "Cell")?;
            if c.len() != 5 {
                return Err(Error::new(Status::InvalidArg, "Cell must have 5 elements."));
            }
            cells.push(Cell {
                attr: js_to_attr(arr_req(&c, 0, "Cell.attr")?, budget)?,
                align: js_to_alignment(arr_req(&c, 1, "Cell.align")?)?,
                row_span: arr_req(&c, 2, "Cell.rowSpan")?,
                col_span: arr_req(&c, 3, "Cell.colSpan")?,
                content: js_to_blocks(arr_req(&c, 4, "Cell.content")?, depth + 1, budget)?,
            });
        }
        rows.push(Row { attr, cells });
    }
    Ok(rows)
}

fn js_to_inline(val: Unknown<'_>, depth: usize, budget: &mut BridgeBudget) -> Result<Inline> {
    check_depth(depth)?;
    budget.take_node()?;
    let (tag, content) = extract_tag_and_content(val)?;
    match tag.as_str() {
        "Str" => Ok(Inline::Str(js_to_text(
            require_content(&tag, content)?,
            "Str",
            budget,
        )?)),
        "Emph" => Ok(Inline::Emph(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Underline" => Ok(Inline::Underline(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Strong" => Ok(Inline::Strong(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Strikeout" => Ok(Inline::Strikeout(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Superscript" => Ok(Inline::Superscript(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Subscript" => Ok(Inline::Subscript(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "SmallCaps" => Ok(Inline::SmallCaps(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Quoted" => {
            let arr = as_array(require_content(&tag, content)?, "Quoted")?;
            if arr.len() != 2 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "Quoted must have 2 elements.",
                ));
            }
            let qt = match extract_enum_tag(arr_req(&arr, 0, "QuoteType")?, "QuoteType")?.as_str() {
                "SingleQuote" => QuoteType::SingleQuote,
                "DoubleQuote" => QuoteType::DoubleQuote,
                other => {
                    return Err(Error::new(
                        Status::InvalidArg,
                        format!("unknown QuoteType '{other}'"),
                    ));
                }
            };
            Ok(Inline::Quoted(
                qt,
                js_to_inlines(arr_req(&arr, 1, "Quoted.inlines")?, depth + 1, budget)?,
            ))
        }
        "Cite" => {
            let arr = as_array(require_content(&tag, content)?, "Cite")?;
            if arr.len() != 2 {
                return Err(Error::new(Status::InvalidArg, "Cite must have 2 elements."));
            }
            let cits_arr = as_array(arr_req(&arr, 0, "Cite.citations")?, "Cite.citations")?;
            let cits_cap = budget.check_seq_len(cits_arr.len() as usize)?;
            let mut cits = Vec::with_capacity(cits_cap);
            for i in 0..cits_arr.len() {
                cits.push(js_to_citation(
                    arr_req(&cits_arr, i, "Citation")?,
                    depth + 1,
                    budget,
                )?);
            }
            Ok(Inline::cite(
                cits,
                js_to_inlines(arr_req(&arr, 1, "Cite.inlines")?, depth + 1, budget)?,
            ))
        }
        "Code" => {
            let arr = as_array(require_content(&tag, content)?, "Code")?;
            if arr.len() != 2 {
                return Err(Error::new(Status::InvalidArg, "Code must have 2 elements."));
            }
            Ok(Inline::code(
                js_to_attr(arr_req(&arr, 0, "Code.attr")?, budget)?,
                arr_req_text(&arr, 1, "Code.text", budget)?,
            ))
        }
        "Space" => Ok(Inline::Space),
        "SoftBreak" => Ok(Inline::SoftBreak),
        "LineBreak" => Ok(Inline::LineBreak),
        "Math" => {
            let arr = as_array(require_content(&tag, content)?, "Math")?;
            if arr.len() != 2 {
                return Err(Error::new(Status::InvalidArg, "Math must have 2 elements."));
            }
            let mt = match extract_enum_tag(arr_req(&arr, 0, "MathType")?, "MathType")?.as_str() {
                "DisplayMath" => MathType::DisplayMath,
                "InlineMath" => MathType::InlineMath,
                other => {
                    return Err(Error::new(
                        Status::InvalidArg,
                        format!("unknown MathType '{other}'"),
                    ));
                }
            };
            Ok(Inline::Math(
                mt,
                arr_req_text(&arr, 1, "Math.text", budget)?,
            ))
        }
        "RawInline" => {
            let arr = as_array(require_content(&tag, content)?, "RawInline")?;
            if arr.len() != 2 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "RawInline must have 2 elements.",
                ));
            }
            Ok(Inline::raw_inline(
                Format::new(arr_req_text(&arr, 0, "RawInline.format", budget)?),
                arr_req_text(&arr, 1, "RawInline.text", budget)?,
            ))
        }
        "Link" => {
            let arr = as_array(require_content(&tag, content)?, "Link")?;
            if arr.len() != 3 {
                return Err(Error::new(Status::InvalidArg, "Link must have 3 elements."));
            }
            Ok(Inline::link(
                js_to_attr(arr_req(&arr, 0, "Link.attr")?, budget)?,
                js_to_inlines(arr_req(&arr, 1, "Link.inlines")?, depth + 1, budget)?,
                js_to_target(arr_req(&arr, 2, "Link.target")?, budget)?,
            ))
        }
        "Image" => {
            let arr = as_array(require_content(&tag, content)?, "Image")?;
            if arr.len() != 3 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "Image must have 3 elements.",
                ));
            }
            Ok(Inline::image(
                js_to_attr(arr_req(&arr, 0, "Image.attr")?, budget)?,
                js_to_inlines(arr_req(&arr, 1, "Image.alt")?, depth + 1, budget)?,
                js_to_target(arr_req(&arr, 2, "Image.target")?, budget)?,
            ))
        }
        "Note" => Ok(Inline::Note(js_to_blocks(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Span" => {
            let arr = as_array(require_content(&tag, content)?, "Span")?;
            if arr.len() != 2 {
                return Err(Error::new(Status::InvalidArg, "Span must have 2 elements."));
            }
            Ok(Inline::span(
                js_to_attr(arr_req(&arr, 0, "Span.attr")?, budget)?,
                js_to_inlines(arr_req(&arr, 1, "Span.inlines")?, depth + 1, budget)?,
            ))
        }
        other => Err(Error::new(
            Status::InvalidArg,
            format!("expected an Inline node, got '{other}'"),
        )),
    }
}

fn js_to_block(val: Unknown<'_>, depth: usize, budget: &mut BridgeBudget) -> Result<Block> {
    check_depth(depth)?;
    budget.take_node()?;
    let (tag, content) = extract_tag_and_content(val)?;
    match tag.as_str() {
        "Plain" => Ok(Block::Plain(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Para" => Ok(Block::Para(js_to_inlines(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "LineBlock" => {
            let arr = as_array(require_content(&tag, content)?, "LineBlock")?;
            let cap = budget.check_seq_len(arr.len() as usize)?;
            let mut lines = Vec::with_capacity(cap);
            for i in 0..arr.len() {
                budget.take_node()?;
                lines.push(js_to_inlines(
                    arr_req(&arr, i, "LineBlock line")?,
                    depth + 1,
                    budget,
                )?);
            }
            Ok(Block::LineBlock(lines))
        }
        "CodeBlock" => {
            let arr = as_array(require_content(&tag, content)?, "CodeBlock")?;
            if arr.len() != 2 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "CodeBlock must have 2 elements.",
                ));
            }
            Ok(Block::code_block(
                js_to_attr(arr_req(&arr, 0, "CodeBlock.attr")?, budget)?,
                arr_req_text(&arr, 1, "CodeBlock.text", budget)?,
            ))
        }
        "RawBlock" => {
            let arr = as_array(require_content(&tag, content)?, "RawBlock")?;
            if arr.len() != 2 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "RawBlock must have 2 elements.",
                ));
            }
            Ok(Block::raw_block(
                Format::new(arr_req_text(&arr, 0, "RawBlock.format", budget)?),
                arr_req_text(&arr, 1, "RawBlock.text", budget)?,
            ))
        }
        "BlockQuote" => Ok(Block::BlockQuote(js_to_blocks(
            require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "OrderedList" => {
            let arr = as_array(require_content(&tag, content)?, "OrderedList")?;
            if arr.len() != 2 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "OrderedList must have 2 elements.",
                ));
            }
            let la = js_to_list_attr(arr_req(&arr, 0, "OrderedList.attr")?)?;
            let items_arr = as_array(arr_req(&arr, 1, "OrderedList.items")?, "OrderedList.items")?;
            let cap = budget.check_seq_len(items_arr.len() as usize)?;
            let mut items = Vec::with_capacity(cap);
            for i in 0..items_arr.len() {
                budget.take_node()?;
                items.push(js_to_blocks(
                    arr_req(&items_arr, i, "OrderedList item")?,
                    depth + 1,
                    budget,
                )?);
            }
            Ok(Block::ordered_list(la, items))
        }
        "BulletList" => {
            let items_arr = as_array(require_content(&tag, content)?, "BulletList")?;
            let cap = budget.check_seq_len(items_arr.len() as usize)?;
            let mut items = Vec::with_capacity(cap);
            for i in 0..items_arr.len() {
                budget.take_node()?;
                items.push(js_to_blocks(
                    arr_req(&items_arr, i, "BulletList item")?,
                    depth + 1,
                    budget,
                )?);
            }
            Ok(Block::BulletList(items))
        }
        "DefinitionList" => {
            let arr = as_array(require_content(&tag, content)?, "DefinitionList")?;
            let cap = budget.check_seq_len(arr.len() as usize)?;
            let mut entries = Vec::with_capacity(cap);
            for i in 0..arr.len() {
                budget.take_node()?;
                let pair = as_array(
                    arr_req(&arr, i, "DefinitionList entry")?,
                    "DefinitionList entry",
                )?;
                if pair.len() != 2 {
                    return Err(Error::new(
                        Status::InvalidArg,
                        "DefinitionList entry must have 2 elements.",
                    ));
                }
                let term =
                    js_to_inlines(arr_req(&pair, 0, "DefinitionList term")?, depth + 1, budget)?;
                let defs_arr = as_array(
                    arr_req(&pair, 1, "DefinitionList defs")?,
                    "DefinitionList defs",
                )?;
                let defs_cap = budget.check_seq_len(defs_arr.len() as usize)?;
                let mut defs = Vec::with_capacity(defs_cap);
                for j in 0..defs_arr.len() {
                    budget.take_node()?;
                    defs.push(js_to_blocks(
                        arr_req(&defs_arr, j, "DefinitionList def")?,
                        depth + 1,
                        budget,
                    )?);
                }
                entries.push((term, defs));
            }
            Ok(Block::DefinitionList(entries))
        }
        "Header" => {
            let arr = as_array(require_content(&tag, content)?, "Header")?;
            if arr.len() != 3 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "Header must have 3 elements.",
                ));
            }
            Ok(Block::header(
                arr_req::<i64>(&arr, 0, "Header.level")?,
                js_to_attr(arr_req(&arr, 1, "Header.attr")?, budget)?,
                js_to_inlines(arr_req(&arr, 2, "Header.inlines")?, depth + 1, budget)?,
            ))
        }
        "HorizontalRule" => Ok(Block::HorizontalRule),
        "Table" => {
            let arr = as_array(require_content(&tag, content)?, "Table")?;
            if arr.len() != 6 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "Table must have 6 elements.",
                ));
            }
            let attr = js_to_attr(arr_req(&arr, 0, "Table.attr")?, budget)?;
            let caption = js_to_caption(arr_req(&arr, 1, "Table.caption")?, depth + 1, budget)?;
            let specs_arr = as_array(arr_req(&arr, 2, "Table.specs")?, "Table.specs")?;
            let specs_cap = budget.check_seq_len(specs_arr.len() as usize)?;
            let mut col_specs = Vec::with_capacity(specs_cap);
            for i in 0..specs_arr.len() {
                budget.take_node()?;
                let pair = as_array(arr_req(&specs_arr, i, "ColSpec")?, "ColSpec")?;
                if pair.len() != 2 {
                    return Err(Error::new(
                        Status::InvalidArg,
                        "ColSpec must have 2 elements.",
                    ));
                }
                col_specs.push(ColSpec {
                    align: js_to_alignment(arr_req(&pair, 0, "ColSpec.align")?)?,
                    width: js_to_col_width(arr_req(&pair, 1, "ColSpec.width")?)?,
                });
            }
            let head_arr = as_array(arr_req(&arr, 3, "TableHead")?, "TableHead")?;
            if head_arr.len() != 2 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "TableHead must have 2 elements.",
                ));
            }
            let head = TableHead {
                attr: js_to_attr(arr_req(&head_arr, 0, "TableHead.attr")?, budget)?,
                rows: js_to_rows(arr_req(&head_arr, 1, "TableHead.rows")?, depth + 1, budget)?,
            };
            let bodies_arr = as_array(arr_req(&arr, 4, "Table.bodies")?, "Table.bodies")?;
            let bodies_cap = budget.check_seq_len(bodies_arr.len() as usize)?;
            let mut bodies = Vec::with_capacity(bodies_cap);
            for i in 0..bodies_arr.len() {
                budget.take_node()?;
                let b = as_array(arr_req(&bodies_arr, i, "TableBody")?, "TableBody")?;
                if b.len() != 4 {
                    return Err(Error::new(
                        Status::InvalidArg,
                        "TableBody must have 4 elements.",
                    ));
                }
                bodies.push(TableBody {
                    attr: js_to_attr(arr_req(&b, 0, "TableBody.attr")?, budget)?,
                    row_head_columns: arr_req(&b, 1, "TableBody.rowHeadColumns")?,
                    head: js_to_rows(arr_req(&b, 2, "TableBody.head")?, depth + 1, budget)?,
                    body: js_to_rows(arr_req(&b, 3, "TableBody.body")?, depth + 1, budget)?,
                });
            }
            let foot_arr = as_array(arr_req(&arr, 5, "TableFoot")?, "TableFoot")?;
            if foot_arr.len() != 2 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "TableFoot must have 2 elements.",
                ));
            }
            let foot = TableFoot {
                attr: js_to_attr(arr_req(&foot_arr, 0, "TableFoot.attr")?, budget)?,
                rows: js_to_rows(arr_req(&foot_arr, 1, "TableFoot.rows")?, depth + 1, budget)?,
            };
            Ok(Block::Table(Box::new(Table {
                attr,
                caption,
                col_specs: col_specs.into(),
                head,
                bodies,
                foot,
            })))
        }
        "Figure" => {
            let arr = as_array(require_content(&tag, content)?, "Figure")?;
            if arr.len() != 3 {
                return Err(Error::new(
                    Status::InvalidArg,
                    "Figure must have 3 elements.",
                ));
            }
            Ok(Block::figure(
                js_to_attr(arr_req(&arr, 0, "Figure.attr")?, budget)?,
                js_to_caption(arr_req(&arr, 1, "Figure.caption")?, depth + 1, budget)?,
                js_to_blocks(arr_req(&arr, 2, "Figure.blocks")?, depth + 1, budget)?,
            ))
        }
        "Div" => {
            let arr = as_array(require_content(&tag, content)?, "Div")?;
            if arr.len() != 2 {
                return Err(Error::new(Status::InvalidArg, "Div must have 2 elements."));
            }
            Ok(Block::div(
                js_to_attr(arr_req(&arr, 0, "Div.attr")?, budget)?,
                js_to_blocks(arr_req(&arr, 1, "Div.blocks")?, depth + 1, budget)?,
            ))
        }
        other => Err(Error::new(
            Status::InvalidArg,
            format!("expected a Block node, got '{other}'"),
        )),
    }
}
