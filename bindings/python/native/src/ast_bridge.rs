//! Zero-copy selective-conversion bridge between Rust `weavon_ast` and Python objects.
//!
//! Only AST nodes whose tag appears in the caller's `callbacks` dict are converted
//! into lightweight Python dicts (`{"t": ..., "c": ...}`). All other nodes remain
//! untouched in Rust memory with zero allocation and zero JSON serialization.

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{
    PyAnyMethods, PyBool, PyDict, PyDictMethods, PyList, PyListMethods, PyString, PyStringMethods,
    PyTuple,
};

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

/// Shared allocation budget enforced across all Python -> Rust AST conversions in one walk.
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

    fn take_nodes(&mut self, count: usize) -> PyResult<()> {
        if count > self.remaining_nodes {
            return Err(PyValueError::new_err(format!(
                "AST bridge node budget exceeded (limit: {MAX_BRIDGE_NODES} nodes)"
            )));
        }
        self.remaining_nodes -= count;
        Ok(())
    }

    fn take_node(&mut self) -> PyResult<()> {
        self.take_nodes(1)
    }

    fn take_bytes(&mut self, bytes: usize) -> PyResult<()> {
        if bytes > self.remaining_bytes {
            return Err(PyValueError::new_err(format!(
                "AST bridge byte budget exceeded (limit: {MAX_BRIDGE_BYTES} bytes)"
            )));
        }
        self.remaining_bytes -= bytes;
        Ok(())
    }

    /// Rejects untrusted sequence lengths exceeding remaining node budget and clamps preallocation.
    fn check_seq_len(&self, len: usize) -> PyResult<usize> {
        if len > self.remaining_nodes {
            return Err(PyValueError::new_err(format!(
                "AST bridge node budget exceeded (sequence length {len} exceeds remaining budget of {} nodes)",
                self.remaining_nodes
            )));
        }
        Ok(len.min(MAX_PREALLOC_CAPACITY))
    }
}

fn check_depth(depth: usize) -> PyResult<()> {
    if depth > MAX_DEPTH {
        return Err(PyValueError::new_err(format!(
            "AST nesting exceeded maximum depth of {MAX_DEPTH}"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Direct metadata, chunk, and diagnostic conversion (no JSON round-trip)

/// Converts Pandoc `Meta` into a plain Python `dict`.
pub fn meta_to_py<'py>(py: Python<'py>, meta: &Meta) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    for (key, value) in &meta.0 {
        dict.set_item(key.as_str(), meta_value_to_py(py, value, 0)?)?;
    }
    Ok(dict)
}

fn meta_value_to_py<'py>(
    py: Python<'py>,
    value: &MetaValue,
    depth: usize,
) -> PyResult<Bound<'py, PyAny>> {
    check_depth(depth)?;
    match value {
        MetaValue::MetaMap(map) => {
            let dict = PyDict::new(py);
            for (k, v) in map {
                dict.set_item(k.as_str(), meta_value_to_py(py, v, depth + 1)?)?;
            }
            Ok(dict.into_any())
        }
        MetaValue::MetaList(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(meta_value_to_py(py, item, depth + 1)?)?;
            }
            Ok(list.into_any())
        }
        MetaValue::MetaBool(b) => Ok(PyBool::new(py, *b).to_owned().into_any()),
        MetaValue::MetaString(s) => Ok(s.as_str().into_pyobject(py)?.into_any()),
        MetaValue::MetaInlines(_) | MetaValue::MetaBlocks(_) => {
            Ok(stringify_meta(value).as_str().into_pyobject(py)?.into_any())
        }
    }
}

/// Converts Rust `DocChunk`s directly into a Python `list[dict]`.
pub fn chunks_to_py<'py>(py: Python<'py>, chunks: &[DocChunk]) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for chunk in chunks {
        let d = PyDict::new(py);
        d.set_item("index", chunk.index)?;
        let heading_path = PyList::new(py, chunk.heading_path.iter().map(String::as_str))?;
        d.set_item("heading_path", heading_path)?;
        d.set_item("markdown", chunk.markdown.as_str())?;
        d.set_item("token_estimate", chunk.token_estimate)?;
        d.set_item("char_count", chunk.char_count)?;
        d.set_item("block_start", chunk.block_start)?;
        d.set_item("block_end", chunk.block_end)?;
        let meta = PyDict::new(py);
        for (k, v) in &chunk.metadata {
            meta.set_item(k.as_str(), v.as_str())?;
        }
        d.set_item("metadata", meta)?;
        out.append(d)?;
    }
    Ok(out)
}

fn location_to_py<'py>(py: Python<'py>, range: &SourceRange) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("file", range.file_name.as_str())?;
    d.set_item("start_line", range.start.line)?;
    d.set_item("start_col", range.start.col)?;
    d.set_item("end_line", range.end.line)?;
    d.set_item("end_col", range.end.col)?;
    Ok(d)
}

/// Converts Rust `Diagnostic`s directly into a Python `list[dict]`.
pub fn diagnostics_to_py<'py>(
    py: Python<'py>,
    diagnostics: &[Diagnostic],
    sources: &SourceMap,
) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for diag in diagnostics {
        let d = PyDict::new(py);
        d.set_item("code", diag.code.as_str())?;
        d.set_item("severity", diag.severity.as_str())?;
        d.set_item("message", diag.message.as_str())?;
        match diag.primary.and_then(|span| sources.lookup_range(span)) {
            Some(range) => d.set_item("location", location_to_py(py, &range)?)?,
            None => d.set_item("location", py.None())?,
        }
        let secondary = PyList::empty(py);
        for labeled in &diag.secondary {
            let sd = PyDict::new(py);
            match sources.lookup_range(labeled.span) {
                Some(range) => sd.set_item("location", location_to_py(py, &range)?)?,
                None => sd.set_item("location", py.None())?,
            }
            sd.set_item("label", labeled.label.as_str())?;
            secondary.append(sd)?;
        }
        d.set_item("secondary", secondary)?;
        d.set_item("help", diag.help.as_deref())?;
        d.set_item("suggestion", diag.suggestion.as_deref())?;
        out.append(d)?;
    }
    Ok(out)
}

/// Converts a `serde_json::Value` into Python objects (used for SARIF JSON).
pub fn json_value_to_py<'py>(
    py: Python<'py>,
    val: &serde_json::Value,
) -> PyResult<Bound<'py, PyAny>> {
    match val {
        serde_json::Value::Null => Ok(py.None().into_bound(py)),
        serde_json::Value::Bool(b) => Ok(PyBool::new(py, *b).to_owned().into_any()),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i.into_pyobject(py)?.into_any())
            } else if let Some(u) = n.as_u64() {
                Ok(u.into_pyobject(py)?.into_any())
            } else {
                Ok(n.as_f64().unwrap_or(0.0).into_pyobject(py)?.into_any())
            }
        }
        serde_json::Value::String(s) => Ok(s.as_str().into_pyobject(py)?.into_any()),
        serde_json::Value::Array(arr) => {
            let list = PyList::empty(py);
            for item in arr {
                list.append(json_value_to_py(py, item)?)?;
            }
            Ok(list.into_any())
        }
        serde_json::Value::Object(map) => {
            let dict = PyDict::new(py);
            for (k, v) in map {
                dict.set_item(k.as_str(), json_value_to_py(py, v)?)?;
            }
            Ok(dict.into_any())
        }
    }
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

struct SelectivePyVisitor<'py> {
    py: Python<'py>,
    blocks: [Option<Bound<'py, PyAny>>; BLOCK_COUNT],
    inlines: [Option<Bound<'py, PyAny>>; INLINE_COUNT],
    any_block: Option<Bound<'py, PyAny>>,
    any_inline: Option<Bound<'py, PyAny>>,
    budget: BridgeBudget,
}

impl<'py> SelectivePyVisitor<'py> {
    fn from_dict(py: Python<'py>, callbacks: &Bound<'py, PyDict>) -> PyResult<(Self, bool)> {
        let mut visitor = Self {
            py,
            blocks: std::array::from_fn(|_| None),
            inlines: std::array::from_fn(|_| None),
            any_block: None,
            any_inline: None,
            budget: BridgeBudget::new(),
        };
        let mut has_any = false;
        for (k, v) in callbacks.iter() {
            let name = extract_tag_str(&k, "callbacks key")?;
            if !v.is_callable() {
                return Err(PyTypeError::new_err(format!(
                    "callback for '{name}' must be callable."
                )));
            }
            if name == "Block" || name == "block" {
                visitor.any_block = Some(v);
                has_any = true;
            } else if name == "Inline" || name == "inline" {
                visitor.any_inline = Some(v);
                has_any = true;
            } else if let Some(idx) = block_index_by_name(&name) {
                visitor.blocks[idx] = Some(v);
                has_any = true;
            } else if let Some(idx) = inline_index_by_name(&name) {
                visitor.inlines[idx] = Some(v);
                has_any = true;
            } else {
                return Err(PyValueError::new_err(format!(
                    "unknown AST node type '{name}' in walk callbacks."
                )));
            }
        }
        Ok((visitor, has_any))
    }
}

impl<'py> TryVisitorMut for SelectivePyVisitor<'py> {
    type Error = PyErr;

    fn visit_block(&mut self, block: Block) -> Result<Vec<Block>, PyErr> {
        let cb = self.blocks[block_index(&block)]
            .as_ref()
            .or(self.any_block.as_ref());
        let Some(cb) = cb else {
            return Ok(vec![block]);
        };
        let py_node = block_to_py(self.py, &block, 0)?;
        let result = cb.call1((py_node,))?;
        if result.is_none() {
            return Ok(vec![block]);
        }
        if let Ok(list) = result.cast::<PyList>() {
            let cap = self.budget.check_seq_len(list.len())?;
            let mut out = Vec::with_capacity(cap);
            for item in list.iter() {
                out.push(py_to_block(&item, 0, &mut self.budget)?);
            }
            return Ok(out);
        }
        if let Ok(tuple) = result.cast::<PyTuple>() {
            let cap = self.budget.check_seq_len(tuple.len())?;
            let mut out = Vec::with_capacity(cap);
            for item in tuple.iter() {
                out.push(py_to_block(&item, 0, &mut self.budget)?);
            }
            return Ok(out);
        }
        Ok(vec![py_to_block(&result, 0, &mut self.budget)?])
    }

    fn visit_inline(&mut self, inline: Inline) -> Result<Vec<Inline>, PyErr> {
        let cb = self.inlines[inline_index(&inline)]
            .as_ref()
            .or(self.any_inline.as_ref());
        let Some(cb) = cb else {
            return Ok(vec![inline]);
        };
        let py_node = inline_to_py(self.py, &inline, 0)?;
        let result = cb.call1((py_node,))?;
        if result.is_none() {
            return Ok(vec![inline]);
        }
        if let Ok(list) = result.cast::<PyList>() {
            let cap = self.budget.check_seq_len(list.len())?;
            let mut out = Vec::with_capacity(cap);
            for item in list.iter() {
                out.push(py_to_inline(&item, 0, &mut self.budget)?);
            }
            return Ok(out);
        }
        if let Ok(tuple) = result.cast::<PyTuple>() {
            let cap = self.budget.check_seq_len(tuple.len())?;
            let mut out = Vec::with_capacity(cap);
            for item in tuple.iter() {
                out.push(py_to_inline(&item, 0, &mut self.budget)?);
            }
            return Ok(out);
        }
        Ok(vec![py_to_inline(&result, 0, &mut self.budget)?])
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
pub fn walk_document_py<'py>(
    py: Python<'py>,
    doc: &Pandoc,
    callbacks: &Bound<'py, PyDict>,
) -> PyResult<Option<Pandoc>> {
    let (mut visitor, has_any) = SelectivePyVisitor::from_dict(py, callbacks)?;
    if !has_any {
        return Ok(None);
    }
    let mut working = doc.clone();
    match try_walk_pandoc(&mut working, &mut visitor, WalkConfig::default()) {
        Ok(()) => {
            if !check_doc_depth(&working, MAX_DEPTH) {
                drop_deep(working);
                return Err(PyValueError::new_err(format!(
                    "walked document exceeds maximum nesting depth of {MAX_DEPTH}"
                )));
            }
            Ok(Some(working))
        }
        Err(WalkError::Visitor(err)) => {
            drop_deep(working);
            Err(err)
        }
        Err(WalkError::StepLimitExceeded { limit }) => {
            drop_deep(working);
            Err(PyValueError::new_err(format!(
                "walk exceeded step limit of {limit}"
            )))
        }
    }
}

// ---------------------------------------------------------------------------
// Direct Rust AST -> Python dict conversion (NO JSON!)

fn tagged<'py>(py: Python<'py>, tag: &str) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("t", tag)?;
    Ok(d)
}

fn tagged_c<'py, V: IntoPyObject<'py>>(
    py: Python<'py>,
    tag: &str,
    content: V,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("t", tag)?;
    d.set_item("c", content)?;
    Ok(d)
}

fn attr_to_py<'py>(py: Python<'py>, attr: &Attr) -> PyResult<Bound<'py, PyList>> {
    let classes = PyList::new(py, attr.classes.iter().map(Text::as_str))?;
    let kvs = PyList::empty(py);
    for (k, v) in &attr.attributes {
        kvs.append(PyList::new(py, [k.as_str(), v.as_str()])?)?;
    }
    let out = PyList::empty(py);
    out.append(attr.id.as_str())?;
    out.append(classes)?;
    out.append(kvs)?;
    Ok(out)
}

fn target_to_py<'py>(py: Python<'py>, target: &Target) -> PyResult<Bound<'py, PyList>> {
    PyList::new(py, [target.url.as_str(), target.title.as_str()])
}

fn inlines_to_py<'py>(
    py: Python<'py>,
    inlines: &[Inline],
    depth: usize,
) -> PyResult<Bound<'py, PyList>> {
    check_depth(depth)?;
    let list = PyList::empty(py);
    for inline in inlines {
        list.append(inline_to_py(py, inline, depth + 1)?)?;
    }
    Ok(list)
}

fn blocks_to_py<'py>(
    py: Python<'py>,
    blocks: &[Block],
    depth: usize,
) -> PyResult<Bound<'py, PyList>> {
    check_depth(depth)?;
    let list = PyList::empty(py);
    for block in blocks {
        list.append(block_to_py(py, block, depth + 1)?)?;
    }
    Ok(list)
}

fn quote_type_to_py<'py>(py: Python<'py>, q: QuoteType) -> PyResult<Bound<'py, PyDict>> {
    tagged(
        py,
        match q {
            QuoteType::SingleQuote => "SingleQuote",
            QuoteType::DoubleQuote => "DoubleQuote",
        },
    )
}

fn math_type_to_py<'py>(py: Python<'py>, m: MathType) -> PyResult<Bound<'py, PyDict>> {
    tagged(
        py,
        match m {
            MathType::DisplayMath => "DisplayMath",
            MathType::InlineMath => "InlineMath",
        },
    )
}

fn citation_to_py<'py>(
    py: Python<'py>,
    c: &Citation,
    depth: usize,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("citationId", c.id.as_str())?;
    d.set_item("citationPrefix", inlines_to_py(py, &c.prefix, depth + 1)?)?;
    d.set_item("citationSuffix", inlines_to_py(py, &c.suffix, depth + 1)?)?;
    let mode = match c.mode {
        CitationMode::AuthorInText => "AuthorInText",
        CitationMode::SuppressAuthor => "SuppressAuthor",
        CitationMode::NormalCitation => "NormalCitation",
    };
    d.set_item("citationMode", tagged(py, mode)?)?;
    d.set_item("citationNoteNum", c.note_num)?;
    d.set_item("citationHash", c.hash)?;
    Ok(d)
}

fn list_attr_to_py<'py>(py: Python<'py>, la: &ListAttributes) -> PyResult<Bound<'py, PyList>> {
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
    let out = PyList::empty(py);
    out.append(la.start)?;
    out.append(tagged(py, style)?)?;
    out.append(tagged(py, delim)?)?;
    Ok(out)
}

fn alignment_to_py<'py>(py: Python<'py>, align: Alignment) -> PyResult<Bound<'py, PyDict>> {
    tagged(
        py,
        match align {
            Alignment::AlignLeft => "AlignLeft",
            Alignment::AlignRight => "AlignRight",
            Alignment::AlignCenter => "AlignCenter",
            Alignment::AlignDefault => "AlignDefault",
        },
    )
}

fn col_width_to_py<'py>(py: Python<'py>, width: ColWidth) -> PyResult<Bound<'py, PyDict>> {
    match width {
        ColWidth::ColWidth(f) => tagged_c(py, "ColWidth", f),
        ColWidth::ColWidthDefault => tagged(py, "ColWidthDefault"),
    }
}

fn caption_to_py<'py>(
    py: Python<'py>,
    caption: &Caption,
    depth: usize,
) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    match &caption.short {
        Some(short) => out.append(inlines_to_py(py, short, depth + 1)?)?,
        None => out.append(py.None())?,
    }
    out.append(blocks_to_py(py, &caption.long, depth + 1)?)?;
    Ok(out)
}

fn row_to_py<'py>(py: Python<'py>, row: &Row, depth: usize) -> PyResult<Bound<'py, PyList>> {
    let cells = PyList::empty(py);
    for cell in &row.cells {
        let c = PyList::empty(py);
        c.append(attr_to_py(py, &cell.attr)?)?;
        c.append(alignment_to_py(py, cell.align)?)?;
        c.append(cell.row_span)?;
        c.append(cell.col_span)?;
        c.append(blocks_to_py(py, &cell.content, depth + 1)?)?;
        cells.append(c)?;
    }
    let out = PyList::empty(py);
    out.append(attr_to_py(py, &row.attr)?)?;
    out.append(cells)?;
    Ok(out)
}

fn rows_to_py<'py>(py: Python<'py>, rows: &[Row], depth: usize) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for row in rows {
        list.append(row_to_py(py, row, depth + 1)?)?;
    }
    Ok(list)
}

fn inline_to_py<'py>(
    py: Python<'py>,
    inline: &Inline,
    depth: usize,
) -> PyResult<Bound<'py, PyDict>> {
    check_depth(depth)?;
    match inline {
        Inline::Str(s) => tagged_c(py, "Str", s.as_str()),
        Inline::Emph(v) => tagged_c(py, "Emph", inlines_to_py(py, v, depth + 1)?),
        Inline::Underline(v) => tagged_c(py, "Underline", inlines_to_py(py, v, depth + 1)?),
        Inline::Strong(v) => tagged_c(py, "Strong", inlines_to_py(py, v, depth + 1)?),
        Inline::Strikeout(v) => tagged_c(py, "Strikeout", inlines_to_py(py, v, depth + 1)?),
        Inline::Superscript(v) => tagged_c(py, "Superscript", inlines_to_py(py, v, depth + 1)?),
        Inline::Subscript(v) => tagged_c(py, "Subscript", inlines_to_py(py, v, depth + 1)?),
        Inline::SmallCaps(v) => tagged_c(py, "SmallCaps", inlines_to_py(py, v, depth + 1)?),
        Inline::Quoted(q, v) => {
            let c = PyList::empty(py);
            c.append(quote_type_to_py(py, *q)?)?;
            c.append(inlines_to_py(py, v, depth + 1)?)?;
            tagged_c(py, "Quoted", c)
        }
        Inline::Cite(b) => {
            let cits = PyList::empty(py);
            for cit in &b.0 {
                cits.append(citation_to_py(py, cit, depth + 1)?)?;
            }
            let c = PyList::empty(py);
            c.append(cits)?;
            c.append(inlines_to_py(py, &b.1, depth + 1)?)?;
            tagged_c(py, "Cite", c)
        }
        Inline::Code(b) => {
            let c = PyList::empty(py);
            c.append(attr_to_py(py, &b.0)?)?;
            c.append(b.1.as_str())?;
            tagged_c(py, "Code", c)
        }
        Inline::Space => tagged(py, "Space"),
        Inline::SoftBreak => tagged(py, "SoftBreak"),
        Inline::LineBreak => tagged(py, "LineBreak"),
        Inline::Math(mt, s) => {
            let c = PyList::empty(py);
            c.append(math_type_to_py(py, *mt)?)?;
            c.append(s.as_str())?;
            tagged_c(py, "Math", c)
        }
        Inline::RawInline(b) => {
            let c = PyList::new(py, [b.0.as_str(), b.1.as_str()])?;
            tagged_c(py, "RawInline", c)
        }
        Inline::Link(b) => {
            let c = PyList::empty(py);
            c.append(attr_to_py(py, &b.0)?)?;
            c.append(inlines_to_py(py, &b.1, depth + 1)?)?;
            c.append(target_to_py(py, &b.2)?)?;
            tagged_c(py, "Link", c)
        }
        Inline::Image(b) => {
            let c = PyList::empty(py);
            c.append(attr_to_py(py, &b.0)?)?;
            c.append(inlines_to_py(py, &b.1, depth + 1)?)?;
            c.append(target_to_py(py, &b.2)?)?;
            tagged_c(py, "Image", c)
        }
        Inline::Note(blocks) => tagged_c(py, "Note", blocks_to_py(py, blocks, depth + 1)?),
        Inline::Span(b) => {
            let c = PyList::empty(py);
            c.append(attr_to_py(py, &b.0)?)?;
            c.append(inlines_to_py(py, &b.1, depth + 1)?)?;
            tagged_c(py, "Span", c)
        }
    }
}

fn block_to_py<'py>(py: Python<'py>, block: &Block, depth: usize) -> PyResult<Bound<'py, PyDict>> {
    check_depth(depth)?;
    match block {
        Block::Plain(v) => tagged_c(py, "Plain", inlines_to_py(py, v, depth + 1)?),
        Block::Para(v) => tagged_c(py, "Para", inlines_to_py(py, v, depth + 1)?),
        Block::LineBlock(lines) => {
            let out = PyList::empty(py);
            for line in lines {
                out.append(inlines_to_py(py, line, depth + 1)?)?;
            }
            tagged_c(py, "LineBlock", out)
        }
        Block::CodeBlock(b) => {
            let c = PyList::empty(py);
            c.append(attr_to_py(py, &b.0)?)?;
            c.append(b.1.as_str())?;
            tagged_c(py, "CodeBlock", c)
        }
        Block::RawBlock(b) => {
            let c = PyList::new(py, [b.0.as_str(), b.1.as_str()])?;
            tagged_c(py, "RawBlock", c)
        }
        Block::BlockQuote(blocks) => {
            tagged_c(py, "BlockQuote", blocks_to_py(py, blocks, depth + 1)?)
        }
        Block::OrderedList(b) => {
            let items = PyList::empty(py);
            for item in &b.1 {
                items.append(blocks_to_py(py, item, depth + 1)?)?;
            }
            let c = PyList::empty(py);
            c.append(list_attr_to_py(py, &b.0)?)?;
            c.append(items)?;
            tagged_c(py, "OrderedList", c)
        }
        Block::BulletList(items) => {
            let out = PyList::empty(py);
            for item in items {
                out.append(blocks_to_py(py, item, depth + 1)?)?;
            }
            tagged_c(py, "BulletList", out)
        }
        Block::DefinitionList(entries) => {
            let out = PyList::empty(py);
            for (term, defs) in entries {
                let pair = PyList::empty(py);
                pair.append(inlines_to_py(py, term, depth + 1)?)?;
                let py_defs = PyList::empty(py);
                for def in defs {
                    py_defs.append(blocks_to_py(py, def, depth + 1)?)?;
                }
                pair.append(py_defs)?;
                out.append(pair)?;
            }
            tagged_c(py, "DefinitionList", out)
        }
        Block::Header(b) => {
            let c = PyList::empty(py);
            c.append(b.0)?;
            c.append(attr_to_py(py, &b.1)?)?;
            c.append(inlines_to_py(py, &b.2, depth + 1)?)?;
            tagged_c(py, "Header", c)
        }
        Block::HorizontalRule => tagged(py, "HorizontalRule"),
        Block::Table(table) => {
            let specs = PyList::empty(py);
            for spec in &table.col_specs {
                let pair = PyList::empty(py);
                pair.append(alignment_to_py(py, spec.align)?)?;
                pair.append(col_width_to_py(py, spec.width)?)?;
                specs.append(pair)?;
            }
            let head = PyList::empty(py);
            head.append(attr_to_py(py, &table.head.attr)?)?;
            head.append(rows_to_py(py, &table.head.rows, depth + 1)?)?;
            let bodies = PyList::empty(py);
            for body in &table.bodies {
                let b_list = PyList::empty(py);
                b_list.append(attr_to_py(py, &body.attr)?)?;
                b_list.append(body.row_head_columns)?;
                b_list.append(rows_to_py(py, &body.head, depth + 1)?)?;
                b_list.append(rows_to_py(py, &body.body, depth + 1)?)?;
                bodies.append(b_list)?;
            }
            let foot = PyList::empty(py);
            foot.append(attr_to_py(py, &table.foot.attr)?)?;
            foot.append(rows_to_py(py, &table.foot.rows, depth + 1)?)?;

            let c = PyList::empty(py);
            c.append(attr_to_py(py, &table.attr)?)?;
            c.append(caption_to_py(py, &table.caption, depth + 1)?)?;
            c.append(specs)?;
            c.append(head)?;
            c.append(bodies)?;
            c.append(foot)?;
            tagged_c(py, "Table", c)
        }
        Block::Figure(b) => {
            let c = PyList::empty(py);
            c.append(attr_to_py(py, &b.0)?)?;
            c.append(caption_to_py(py, &b.1, depth + 1)?)?;
            c.append(blocks_to_py(py, &b.2, depth + 1)?)?;
            tagged_c(py, "Figure", c)
        }
        Block::Div(b) => {
            let c = PyList::empty(py);
            c.append(attr_to_py(py, &b.0)?)?;
            c.append(blocks_to_py(py, &b.1, depth + 1)?)?;
            tagged_c(py, "Div", c)
        }
    }
}

// ---------------------------------------------------------------------------
// Direct Python dict / weavon.ast.Node -> Rust AST conversion (NO JSON!)

fn extract_tag_str(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<String> {
    let s = obj
        .cast::<PyString>()
        .map_err(|_| PyTypeError::new_err(format!("{what} must be a string.")))?;
    if s.len()? > MAX_TAG_BYTES {
        return Err(PyValueError::new_err(format!(
            "{what} exceeds maximum tag length of {MAX_TAG_BYTES} bytes."
        )));
    }
    let cow = s
        .to_cow()
        .map_err(|err| PyValueError::new_err(format!("{what} is not valid UTF-8: {err}")))?;
    if cow.len() > MAX_TAG_BYTES {
        return Err(PyValueError::new_err(format!(
            "{what} exceeds maximum tag length of {MAX_TAG_BYTES} bytes."
        )));
    }
    Ok(cow.into_owned())
}

fn extract_tag_and_content<'py>(
    obj: &Bound<'py, PyAny>,
) -> PyResult<(String, Option<Bound<'py, PyAny>>)> {
    if let Ok(dict) = obj.cast::<PyDict>() {
        let tag_obj = dict
            .get_item("t")?
            .ok_or_else(|| PyTypeError::new_err("AST node dict must have a 't' key."))?;
        let tag = extract_tag_str(&tag_obj, "AST node 't'")?;
        let content = dict.get_item("c")?;
        return Ok((tag, content));
    }
    // Also support `weavon.ast.Node` (`Inline` / `Block`) instances directly!
    if obj.hasattr("t")? {
        let tag = extract_tag_str(&obj.getattr("t")?, "AST node 't'")?;
        let content = if obj.hasattr("c")? {
            let c = obj.getattr("c")?;
            // `weavon.ast.NO_CONTENT` sentinel represents no content.
            if c.get_type().name()? == "_NoContent" {
                None
            } else {
                Some(c)
            }
        } else {
            None
        };
        return Ok((tag, content));
    }
    Err(PyTypeError::new_err(
        "AST node must be a dict with 't' (and optional 'c') or a weavon.ast.Node.",
    ))
}

fn require_content<'py>(
    tag: &str,
    content: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    content.ok_or_else(|| PyValueError::new_err(format!("AST node '{tag}' requires a 'c' field.")))
}

fn py_seq_exact<'py>(
    obj: &Bound<'py, PyAny>,
    expected: usize,
    what: &str,
    err_msg: &str,
) -> PyResult<Vec<Bound<'py, PyAny>>> {
    if let Ok(list) = obj.cast::<PyList>() {
        if list.len() != expected {
            return Err(PyValueError::new_err(err_msg.to_owned()));
        }
        return Ok(list.iter().collect());
    }
    if let Ok(tuple) = obj.cast::<PyTuple>() {
        if tuple.len() != expected {
            return Err(PyValueError::new_err(err_msg.to_owned()));
        }
        return Ok(tuple.iter().collect());
    }
    Err(PyTypeError::new_err(format!(
        "expected list or tuple for {what}"
    )))
}

fn py_seq_map<T>(
    obj: &Bound<'_, PyAny>,
    what: &str,
    budget: &mut BridgeBudget,
    mut f: impl FnMut(&Bound<'_, PyAny>, &mut BridgeBudget) -> PyResult<T>,
) -> PyResult<Vec<T>> {
    if let Ok(list) = obj.cast::<PyList>() {
        let cap = budget.check_seq_len(list.len())?;
        let mut out = Vec::with_capacity(cap);
        for item in list.iter() {
            out.push(f(&item, budget)?);
        }
        return Ok(out);
    }
    if let Ok(tuple) = obj.cast::<PyTuple>() {
        let cap = budget.check_seq_len(tuple.len())?;
        let mut out = Vec::with_capacity(cap);
        for item in tuple.iter() {
            out.push(f(&item, budget)?);
        }
        return Ok(out);
    }
    Err(PyTypeError::new_err(format!(
        "expected list or tuple for {what}"
    )))
}

fn py_to_text(obj: &Bound<'_, PyAny>, what: &str, budget: &mut BridgeBudget) -> PyResult<Text> {
    let s = obj
        .cast::<PyString>()
        .map_err(|_| PyTypeError::new_err(format!("expected str for {what}")))?;
    // Check character count before UTF-8 conversion (UTF-8 bytes >= char count).
    let char_len = s.len()?;
    if char_len > budget.remaining_bytes {
        return Err(PyValueError::new_err(format!(
            "AST bridge byte budget exceeded (limit: {MAX_BRIDGE_BYTES} bytes)"
        )));
    }
    let cow = s
        .to_cow()
        .map_err(|err| PyValueError::new_err(format!("{what} is not valid UTF-8: {err}")))?;
    budget.take_bytes(cow.len())?;
    Ok(Text::from(cow.as_ref()))
}

fn py_to_attr(obj: &Bound<'_, PyAny>, budget: &mut BridgeBudget) -> PyResult<Attr> {
    let items = py_seq_exact(
        obj,
        3,
        "Attr",
        "Attr must have 3 elements [id, classes, kvs].",
    )?;
    let id = py_to_text(&items[0], "Attr.id", budget)?;
    let classes = py_seq_map(&items[1], "Attr.classes", budget, |c, b| {
        b.take_node()?;
        py_to_text(c, "class", b)
    })?;
    let attributes = py_seq_map(&items[2], "Attr.attributes", budget, |pair, b| {
        b.take_node()?;
        let kv = py_seq_exact(
            pair,
            2,
            "Attr key-value pair",
            "Attr pair must have 2 elements [key, value].",
        )?;
        Ok((
            py_to_text(&kv[0], "attr key", b)?,
            py_to_text(&kv[1], "attr val", b)?,
        ))
    })?;
    Ok(Attr {
        id,
        classes,
        attributes,
    })
}

fn py_to_target(obj: &Bound<'_, PyAny>, budget: &mut BridgeBudget) -> PyResult<Target> {
    let items = py_seq_exact(
        obj,
        2,
        "Target",
        "Target must have 2 elements [url, title].",
    )?;
    Ok(Target {
        url: py_to_text(&items[0], "Target.url", budget)?,
        title: py_to_text(&items[1], "Target.title", budget)?,
    })
}

fn extract_enum_tag(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<String> {
    if obj.is_instance_of::<PyString>() {
        return extract_tag_str(obj, what);
    }
    let (tag, _) = extract_tag_and_content(obj)
        .map_err(|_| PyTypeError::new_err(format!("expected tagged dict or str for {what}")))?;
    Ok(tag)
}

fn py_to_inlines(
    obj: &Bound<'_, PyAny>,
    depth: usize,
    budget: &mut BridgeBudget,
) -> PyResult<Vec<Inline>> {
    check_depth(depth)?;
    py_seq_map(obj, "Inline list", budget, |item, b| {
        py_to_inline(item, depth + 1, b)
    })
}

fn py_to_blocks(
    obj: &Bound<'_, PyAny>,
    depth: usize,
    budget: &mut BridgeBudget,
) -> PyResult<Vec<Block>> {
    check_depth(depth)?;
    py_seq_map(obj, "Block list", budget, |item, b| {
        py_to_block(item, depth + 1, b)
    })
}

fn py_to_citation(
    obj: &Bound<'_, PyAny>,
    depth: usize,
    budget: &mut BridgeBudget,
) -> PyResult<Citation> {
    budget.take_node()?;
    let dict = obj
        .cast::<PyDict>()
        .map_err(|_| PyTypeError::new_err("Citation must be a dict."))?;
    let get = |key: &str| -> PyResult<Bound<'_, PyAny>> {
        dict.get_item(key)?
            .ok_or_else(|| PyValueError::new_err(format!("Citation missing '{key}'.")))
    };
    let mode_tag = extract_enum_tag(&get("citationMode")?, "CitationMode")?;
    let mode = match mode_tag.as_str() {
        "AuthorInText" => CitationMode::AuthorInText,
        "SuppressAuthor" => CitationMode::SuppressAuthor,
        "NormalCitation" => CitationMode::NormalCitation,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown CitationMode '{other}'"
            )));
        }
    };
    Ok(Citation {
        id: py_to_text(&get("citationId")?, "citationId", budget)?,
        prefix: py_to_inlines(&get("citationPrefix")?, depth + 1, budget)?,
        suffix: py_to_inlines(&get("citationSuffix")?, depth + 1, budget)?,
        mode,
        note_num: get("citationNoteNum")?.extract()?,
        hash: get("citationHash")?.extract()?,
    })
}

fn py_to_list_attr(obj: &Bound<'_, PyAny>) -> PyResult<ListAttributes> {
    let items = py_seq_exact(
        obj,
        3,
        "ListAttributes",
        "ListAttributes must have 3 elements [start, style, delim].",
    )?;
    let start: i64 = items[0].extract()?;
    let style = match extract_enum_tag(&items[1], "ListNumberStyle")?.as_str() {
        "DefaultStyle" => ListNumberStyle::DefaultStyle,
        "Example" => ListNumberStyle::Example,
        "Decimal" => ListNumberStyle::Decimal,
        "LowerRoman" => ListNumberStyle::LowerRoman,
        "UpperRoman" => ListNumberStyle::UpperRoman,
        "LowerAlpha" => ListNumberStyle::LowerAlpha,
        "UpperAlpha" => ListNumberStyle::UpperAlpha,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown ListNumberStyle '{other}'"
            )));
        }
    };
    let delim = match extract_enum_tag(&items[2], "ListNumberDelim")?.as_str() {
        "DefaultDelim" => ListNumberDelim::DefaultDelim,
        "Period" => ListNumberDelim::Period,
        "OneParen" => ListNumberDelim::OneParen,
        "TwoParens" => ListNumberDelim::TwoParens,
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown ListNumberDelim '{other}'"
            )));
        }
    };
    Ok(ListAttributes {
        start,
        style,
        delim,
    })
}

fn py_to_alignment(obj: &Bound<'_, PyAny>) -> PyResult<Alignment> {
    match extract_enum_tag(obj, "Alignment")?.as_str() {
        "AlignLeft" => Ok(Alignment::AlignLeft),
        "AlignRight" => Ok(Alignment::AlignRight),
        "AlignCenter" => Ok(Alignment::AlignCenter),
        "AlignDefault" => Ok(Alignment::AlignDefault),
        other => Err(PyValueError::new_err(format!(
            "unknown Alignment '{other}'"
        ))),
    }
}

fn py_to_col_width(obj: &Bound<'_, PyAny>) -> PyResult<ColWidth> {
    let (tag, content) = extract_tag_and_content(obj)?;
    match tag.as_str() {
        "ColWidthDefault" => Ok(ColWidth::ColWidthDefault),
        "ColWidth" => {
            let f: f64 = require_content("ColWidth", content)?.extract()?;
            Ok(ColWidth::ColWidth(f))
        }
        other => Err(PyValueError::new_err(format!("unknown ColWidth '{other}'"))),
    }
}

fn py_to_caption(
    obj: &Bound<'_, PyAny>,
    depth: usize,
    budget: &mut BridgeBudget,
) -> PyResult<Caption> {
    let items = py_seq_exact(
        obj,
        2,
        "Caption",
        "Caption must have 2 elements [short, long].",
    )?;
    let short = if items[0].is_none() {
        None
    } else {
        Some(py_to_inlines(&items[0], depth + 1, budget)?)
    };
    let long = py_to_blocks(&items[1], depth + 1, budget)?;
    Ok(Caption { short, long })
}

fn py_to_rows(
    obj: &Bound<'_, PyAny>,
    depth: usize,
    budget: &mut BridgeBudget,
) -> PyResult<Vec<Row>> {
    py_seq_map(obj, "Row list", budget, |row_obj, b| {
        b.take_node()?;
        let pair = py_seq_exact(row_obj, 2, "Row", "Row must have 2 elements [attr, cells].")?;
        let attr = py_to_attr(&pair[0], b)?;
        let cells = py_seq_map(&pair[1], "Cell list", b, |cell_obj, b| {
            b.take_node()?;
            let fields = py_seq_exact(
                cell_obj,
                5,
                "Cell",
                "Cell must have 5 elements [attr, align, rowSpan, colSpan, content].",
            )?;
            Ok(Cell {
                attr: py_to_attr(&fields[0], b)?,
                align: py_to_alignment(&fields[1])?,
                row_span: fields[2].extract()?,
                col_span: fields[3].extract()?,
                content: py_to_blocks(&fields[4], depth + 1, b)?,
            })
        })?;
        Ok(Row { attr, cells })
    })
}

fn py_to_inline(
    obj: &Bound<'_, PyAny>,
    depth: usize,
    budget: &mut BridgeBudget,
) -> PyResult<Inline> {
    check_depth(depth)?;
    budget.take_node()?;
    let (tag, content) = extract_tag_and_content(obj)?;
    match tag.as_str() {
        "Str" => Ok(Inline::Str(py_to_text(
            &require_content(&tag, content)?,
            "Str",
            budget,
        )?)),
        "Emph" => Ok(Inline::Emph(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Underline" => Ok(Inline::Underline(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Strong" => Ok(Inline::Strong(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Strikeout" => Ok(Inline::Strikeout(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Superscript" => Ok(Inline::Superscript(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Subscript" => Ok(Inline::Subscript(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "SmallCaps" => Ok(Inline::SmallCaps(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Quoted" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "Quoted",
                "Quoted must have 2 elements.",
            )?;
            let qt = match extract_enum_tag(&items[0], "QuoteType")?.as_str() {
                "SingleQuote" => QuoteType::SingleQuote,
                "DoubleQuote" => QuoteType::DoubleQuote,
                other => {
                    return Err(PyValueError::new_err(format!(
                        "unknown QuoteType '{other}'"
                    )));
                }
            };
            Ok(Inline::Quoted(
                qt,
                py_to_inlines(&items[1], depth + 1, budget)?,
            ))
        }
        "Cite" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "Cite",
                "Cite must have 2 elements.",
            )?;
            let cits = py_seq_map(&items[0], "Citations", budget, |c, b| {
                py_to_citation(c, depth + 1, b)
            })?;
            Ok(Inline::cite(
                cits,
                py_to_inlines(&items[1], depth + 1, budget)?,
            ))
        }
        "Code" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "Code",
                "Code must have 2 elements [attr, text].",
            )?;
            Ok(Inline::code(
                py_to_attr(&items[0], budget)?,
                py_to_text(&items[1], "Code.text", budget)?,
            ))
        }
        "Space" => Ok(Inline::Space),
        "SoftBreak" => Ok(Inline::SoftBreak),
        "LineBreak" => Ok(Inline::LineBreak),
        "Math" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "Math",
                "Math must have 2 elements [type, text].",
            )?;
            let mt = match extract_enum_tag(&items[0], "MathType")?.as_str() {
                "DisplayMath" => MathType::DisplayMath,
                "InlineMath" => MathType::InlineMath,
                other => return Err(PyValueError::new_err(format!("unknown MathType '{other}'"))),
            };
            Ok(Inline::Math(
                mt,
                py_to_text(&items[1], "Math.text", budget)?,
            ))
        }
        "RawInline" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "RawInline",
                "RawInline must have 2 elements [format, text].",
            )?;
            Ok(Inline::raw_inline(
                Format::new(py_to_text(&items[0], "RawInline.format", budget)?),
                py_to_text(&items[1], "RawInline.text", budget)?,
            ))
        }
        "Link" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                3,
                "Link",
                "Link must have 3 elements [attr, content, target].",
            )?;
            Ok(Inline::link(
                py_to_attr(&items[0], budget)?,
                py_to_inlines(&items[1], depth + 1, budget)?,
                py_to_target(&items[2], budget)?,
            ))
        }
        "Image" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                3,
                "Image",
                "Image must have 3 elements [attr, alt, target].",
            )?;
            Ok(Inline::image(
                py_to_attr(&items[0], budget)?,
                py_to_inlines(&items[1], depth + 1, budget)?,
                py_to_target(&items[2], budget)?,
            ))
        }
        "Note" => Ok(Inline::Note(py_to_blocks(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Span" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "Span",
                "Span must have 2 elements [attr, content].",
            )?;
            Ok(Inline::span(
                py_to_attr(&items[0], budget)?,
                py_to_inlines(&items[1], depth + 1, budget)?,
            ))
        }
        other => Err(PyTypeError::new_err(format!(
            "expected an Inline node, got '{other}'"
        ))),
    }
}

fn py_to_block(obj: &Bound<'_, PyAny>, depth: usize, budget: &mut BridgeBudget) -> PyResult<Block> {
    check_depth(depth)?;
    budget.take_node()?;
    let (tag, content) = extract_tag_and_content(obj)?;
    match tag.as_str() {
        "Plain" => Ok(Block::Plain(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "Para" => Ok(Block::Para(py_to_inlines(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "LineBlock" => {
            let lines = py_seq_map(
                &require_content(&tag, content)?,
                "LineBlock",
                budget,
                |line, b| {
                    b.take_node()?;
                    py_to_inlines(line, depth + 1, b)
                },
            )?;
            Ok(Block::LineBlock(lines))
        }
        "CodeBlock" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "CodeBlock",
                "CodeBlock must have 2 elements [attr, text].",
            )?;
            Ok(Block::code_block(
                py_to_attr(&items[0], budget)?,
                py_to_text(&items[1], "CodeBlock.text", budget)?,
            ))
        }
        "RawBlock" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "RawBlock",
                "RawBlock must have 2 elements [format, text].",
            )?;
            Ok(Block::raw_block(
                Format::new(py_to_text(&items[0], "RawBlock.format", budget)?),
                py_to_text(&items[1], "RawBlock.text", budget)?,
            ))
        }
        "BlockQuote" => Ok(Block::BlockQuote(py_to_blocks(
            &require_content(&tag, content)?,
            depth + 1,
            budget,
        )?)),
        "OrderedList" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "OrderedList",
                "OrderedList must have 2 elements [listAttr, items].",
            )?;
            let la = py_to_list_attr(&items[0])?;
            let list_items = py_seq_map(&items[1], "OrderedList items", budget, |item, b| {
                b.take_node()?;
                py_to_blocks(item, depth + 1, b)
            })?;
            Ok(Block::ordered_list(la, list_items))
        }
        "BulletList" => {
            let list_items = py_seq_map(
                &require_content(&tag, content)?,
                "BulletList",
                budget,
                |item, b| {
                    b.take_node()?;
                    py_to_blocks(item, depth + 1, b)
                },
            )?;
            Ok(Block::BulletList(list_items))
        }
        "DefinitionList" => {
            let entries = py_seq_map(
                &require_content(&tag, content)?,
                "DefinitionList",
                budget,
                |entry, b| {
                    b.take_node()?;
                    let pair = py_seq_exact(
                        entry,
                        2,
                        "DefinitionList entry",
                        "DefinitionList entry must have 2 elements [term, defs].",
                    )?;
                    let term = py_to_inlines(&pair[0], depth + 1, b)?;
                    let defs = py_seq_map(&pair[1], "DefinitionList defs", b, |d, b| {
                        b.take_node()?;
                        py_to_blocks(d, depth + 1, b)
                    })?;
                    Ok((term, defs))
                },
            )?;
            Ok(Block::DefinitionList(entries))
        }
        "Header" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                3,
                "Header",
                "Header must have 3 elements [level, attr, inlines].",
            )?;
            Ok(Block::header(
                items[0].extract()?,
                py_to_attr(&items[1], budget)?,
                py_to_inlines(&items[2], depth + 1, budget)?,
            ))
        }
        "HorizontalRule" => Ok(Block::HorizontalRule),
        "Table" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                6,
                "Table",
                "Table must have 6 elements [attr, caption, specs, head, bodies, foot].",
            )?;
            let attr = py_to_attr(&items[0], budget)?;
            let caption = py_to_caption(&items[1], depth + 1, budget)?;
            let col_specs = py_seq_map(&items[2], "ColSpec list", budget, |spec, b| {
                b.take_node()?;
                let pair = py_seq_exact(
                    spec,
                    2,
                    "ColSpec",
                    "ColSpec must have 2 elements [align, width].",
                )?;
                Ok(ColSpec {
                    align: py_to_alignment(&pair[0])?,
                    width: py_to_col_width(&pair[1])?,
                })
            })?;
            let head_pair = py_seq_exact(
                &items[3],
                2,
                "TableHead",
                "TableHead must have 2 elements [attr, rows].",
            )?;
            let head = TableHead {
                attr: py_to_attr(&head_pair[0], budget)?,
                rows: py_to_rows(&head_pair[1], depth + 1, budget)?,
            };
            let bodies = py_seq_map(&items[4], "TableBody list", budget, |body_obj, b| {
                b.take_node()?;
                let parts = py_seq_exact(
                    body_obj,
                    4,
                    "TableBody",
                    "TableBody must have 4 elements [attr, rowHeadCols, head, body].",
                )?;
                Ok(TableBody {
                    attr: py_to_attr(&parts[0], b)?,
                    row_head_columns: parts[1].extract()?,
                    head: py_to_rows(&parts[2], depth + 1, b)?,
                    body: py_to_rows(&parts[3], depth + 1, b)?,
                })
            })?;
            let foot_pair = py_seq_exact(
                &items[5],
                2,
                "TableFoot",
                "TableFoot must have 2 elements [attr, rows].",
            )?;
            let foot = TableFoot {
                attr: py_to_attr(&foot_pair[0], budget)?,
                rows: py_to_rows(&foot_pair[1], depth + 1, budget)?,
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
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                3,
                "Figure",
                "Figure must have 3 elements [attr, caption, blocks].",
            )?;
            Ok(Block::figure(
                py_to_attr(&items[0], budget)?,
                py_to_caption(&items[1], depth + 1, budget)?,
                py_to_blocks(&items[2], depth + 1, budget)?,
            ))
        }
        "Div" => {
            let items = py_seq_exact(
                &require_content(&tag, content)?,
                2,
                "Div",
                "Div must have 2 elements [attr, blocks].",
            )?;
            Ok(Block::div(
                py_to_attr(&items[0], budget)?,
                py_to_blocks(&items[1], depth + 1, budget)?,
            ))
        }
        other => Err(PyTypeError::new_err(format!(
            "expected a Block node, got '{other}'"
        ))),
    }
}
