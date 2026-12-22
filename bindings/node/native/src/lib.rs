//! Zero-copy Node.js N-API native addon for Weavon (`weavon.node`).

mod ast_bridge;
mod engine;
mod pool;
mod request;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use napi::bindgen_prelude::{
    Array, Buffer, Either, Function, Object, This, Uint8ArraySlice, Unknown,
};
use napi::{Env, Error, JsValue, Result, Status, ValueType};
use napi_derive::napi;

use weavon_ast::{Pandoc, drop_deep, json};
use weavon_core::{CompatMode, Limits, Output};

use crate::ast_bridge::{chunks_to_js, diagnostics_to_js, meta_to_js, walk_document_js};
use crate::engine::{
    LintOutput, build_context, chunk_doc, lint_doc, parse_compat, parse_math, render_document,
    render_pdf,
};
use crate::request::{AskArgs, HostReply, Request, RequestOutput, read_document};

const DOC_BUSY_MSG: &str = "Document is busy (active operation or walk in progress)";

fn doc_busy_error() -> Error {
    Error::new(Status::GenericFailure, DOC_BUSY_MSG)
}

/// RAII checkout guard that briefly locks `Document`'s slot, takes ownership of the
/// `Pandoc` AST, releases the mutex immediately, and restores the AST on drop (even on
/// JS throw or Rust error). Ensures the mutex is NEVER held across JS callbacks.
struct DocCheckout {
    slot: Arc<Mutex<Option<Pandoc>>>,
    doc: Pandoc,
}

impl DocCheckout {
    fn acquire(slot: &Arc<Mutex<Option<Pandoc>>>) -> Result<Self> {
        let mut guard = slot
            .lock()
            .map_err(|_| Error::new(Status::GenericFailure, "document lock was poisoned"))?;
        let doc = guard.take().ok_or_else(doc_busy_error)?;
        drop(guard);
        Ok(Self {
            slot: Arc::clone(slot),
            doc,
        })
    }

    fn doc(&self) -> &Pandoc {
        &self.doc
    }

    fn replace(&mut self, updated: Pandoc) {
        let old = std::mem::replace(&mut self.doc, updated);
        drop_deep(old);
    }
}

impl Drop for DocCheckout {
    fn drop(&mut self) {
        let doc = std::mem::take(&mut self.doc);
        if Arc::strong_count(&self.slot) == 1 {
            drop_deep(doc);
            return;
        }
        match self.slot.lock() {
            Ok(mut guard) => {
                *guard = Some(doc);
            }
            Err(mut poisoned) => {
                **poisoned.get_mut() = Some(doc);
            }
        }
    }
}

fn extract_opt_string(options: Option<&Object<'_>>, key: &str) -> Result<Option<String>> {
    let Some(opts) = options else {
        return Ok(None);
    };
    let val: Option<Unknown<'_>> = opts.get(key)?;
    let Some(val) = val else {
        return Ok(None);
    };
    if matches!(val.get_type()?, ValueType::Undefined | ValueType::Null) {
        return Ok(None);
    }
    opts.get::<String>(key)
}

fn extract_opt_bool(options: Option<&Object<'_>>, key: &str) -> Result<bool> {
    let Some(opts) = options else {
        return Ok(false);
    };
    let val: Option<Unknown<'_>> = opts.get(key)?;
    let Some(val) = val else {
        return Ok(false);
    };
    if matches!(val.get_type()?, ValueType::Undefined | ValueType::Null) {
        return Ok(false);
    }
    Ok(opts.get::<bool>(key)?.unwrap_or(false))
}

fn extract_opt_i64(options: Option<&Object<'_>>, key: &str) -> Result<Option<i64>> {
    let Some(opts) = options else {
        return Ok(None);
    };
    let val: Option<Unknown<'_>> = opts.get(key)?;
    let Some(val) = val else {
        return Ok(None);
    };
    if matches!(val.get_type()?, ValueType::Undefined | ValueType::Null) {
        return Ok(None);
    }
    opts.get::<i64>(key)
}

fn extract_opt_usize(options: Option<&Object<'_>>, key: &str) -> Result<Option<usize>> {
    let Some(v) = extract_opt_i64(options, key)? else {
        return Ok(None);
    };
    if v < 0 {
        return Err(Error::new(
            Status::InvalidArg,
            format!("{key} must be a non-negative integer."),
        ));
    }
    Ok(Some(v as usize))
}

fn extract_standards(options: Option<&Object<'_>>) -> Result<Option<Vec<String>>> {
    let Some(opts) = options else {
        return Ok(None);
    };
    let val: Option<Unknown<'_>> = opts.get("standard")?;
    let Some(val) = val else {
        return Ok(None);
    };
    if matches!(val.get_type()?, ValueType::Undefined | ValueType::Null) {
        return Ok(None);
    }
    if val.get_type()? == ValueType::String {
        let s: String = opts.get("standard")?.unwrap_or_default();
        return Ok(Some(vec![s]));
    }
    if val.is_array()? {
        let arr: Array<'_> = opts.get("standard")?.ok_or_else(|| {
            Error::new(
                Status::InvalidArg,
                "standard must be a string or string array.",
            )
        })?;
        let mut out = Vec::with_capacity(arr.len() as usize);
        for i in 0..arr.len() {
            let item: String = arr.get(i)?.ok_or_else(|| {
                Error::new(Status::InvalidArg, "standard entries must be strings.")
            })?;
            out.push(item);
        }
        return Ok(Some(out));
    }
    Err(Error::new(
        Status::InvalidArg,
        "standard must be a string or string array.",
    ))
}

fn extract_media(options: Option<&Object<'_>>) -> Result<BTreeMap<String, Vec<u8>>> {
    let Some(opts) = options else {
        return Ok(BTreeMap::new());
    };
    let val: Option<Unknown<'_>> = opts.get("media")?;
    let Some(val) = val else {
        return Ok(BTreeMap::new());
    };
    if matches!(val.get_type()?, ValueType::Undefined | ValueType::Null) {
        return Ok(BTreeMap::new());
    }
    if val.get_type()? != ValueType::Object || val.is_array()? {
        return Err(Error::new(
            Status::InvalidArg,
            "the media option must be an object that maps paths to files.",
        ));
    }
    let media_obj: Object<'_> = opts
        .get("media")?
        .ok_or_else(|| Error::new(Status::InvalidArg, "media must be an object."))?;
    let mut files = Vec::new();
    let mut total = 0_u64;
    for path in Object::keys(&media_obj)? {
        let file: Uint8ArraySlice<'_> = media_obj.get(&path)?.ok_or_else(|| {
            Error::new(Status::InvalidArg, format!("invalid media entry '{path}'"))
        })?;
        total = total.saturating_add(file.len() as u64);
        files.push((path, file));
    }
    let limit = Limits::restricted().max_input_size;
    if total > limit {
        return Err(Error::new(
            Status::InvalidArg,
            format!("the media files are larger than the limit of {limit} bytes."),
        ));
    }
    let files = files.into_iter();
    Ok(files.map(|(path, file)| (path, file.to_vec())).collect())
}

fn output_to_either(output: Output) -> Either<String, Buffer> {
    match output {
        Output::Text(text) => Either::A(text.into_string()),
        Output::Binary(bytes) => Either::B(Buffer::from(bytes)),
    }
}

fn lint_output_to_js<'env>(env: &'env Env, out: LintOutput) -> Result<Unknown<'env>> {
    match out {
        LintOutput::Diagnostics(findings, sources) => {
            Ok(diagnostics_to_js(env, &findings, &sources)?.to_unknown())
        }
        LintOutput::SarifJson(text) => {
            let val: serde_json::Value = serde_json::from_str(&text)
                .map_err(|e| Error::new(Status::GenericFailure, e.to_string()))?;
            env.to_js_value(&val)
        }
        LintOutput::Human(text) => Ok(env.create_string(&text)?.to_unknown()),
    }
}

/// In-memory Weavon document holding the Rust `Pandoc` AST directly (`Arc<Mutex<Option<Pandoc>>>`).
#[napi]
pub struct Document {
    inner: Arc<Mutex<Option<Pandoc>>>,
}

impl Drop for Document {
    fn drop(&mut self) {
        if let Some(mutex) = Arc::get_mut(&mut self.inner)
            && let Ok(slot) = mutex.get_mut()
            && let Some(doc) = slot.take()
        {
            drop_deep(doc);
        }
    }
}

#[napi]
impl Document {
    /// Reads a document into Rust memory. The result has the document, or the
    /// code and the data of the error.
    #[napi]
    pub fn parse(
        env: Env,
        request: Request,
        ask: Function<'_, AskArgs, HostReply>,
    ) -> Result<Either<Document, RequestOutput>> {
        Ok(match read_document(&env, request, &ask)? {
            Ok(doc) => Either::A(Document {
                inner: Arc::new(Mutex::new(Some(doc))),
            }),
            Err(output) => Either::B(output),
        })
    }

    /// Renders this document directly from Rust memory into `to` format (`string` or `Buffer`).
    #[napi]
    pub fn to_format(
        &self,
        to: String,
        options: Option<Object<'_>>,
    ) -> Result<Either<String, Buffer>> {
        let compat_str = extract_opt_string(options.as_ref(), "compat")?;
        let mode = parse_compat(compat_str.as_deref())?;
        let standalone = extract_opt_bool(options.as_ref(), "standalone")?;
        let math_str = extract_opt_string(options.as_ref(), "math")?;
        let math = parse_math(math_str.as_deref(), mode)?;
        let source_date_epoch = extract_opt_i64(options.as_ref(), "sourceDateEpoch")?;
        let media = extract_media(options.as_ref())?;
        let mut ctx = build_context(mode, source_date_epoch, media)?;
        let checkout = DocCheckout::acquire(&self.inner)?;
        let res = render_document(checkout.doc(), &to, mode, standalone, math, &mut ctx);
        drop(checkout);
        Ok(output_to_either(res?))
    }

    /// Renders this document directly to PDF bytes using the embedded PDF engine.
    #[napi]
    pub fn to_pdf(&self, options: Option<Object<'_>>) -> Result<Buffer> {
        let preset = extract_opt_string(options.as_ref(), "preset")?;
        let standards = extract_standards(options.as_ref())?;
        let css = extract_opt_string(options.as_ref(), "css")?;
        let source_date_epoch = extract_opt_i64(options.as_ref(), "sourceDateEpoch")?;
        let media = extract_media(options.as_ref())?;
        let mut ctx = build_context(CompatMode::Native, source_date_epoch, media)?;
        let checkout = DocCheckout::acquire(&self.inner)?;
        let res = render_pdf(
            checkout.doc(),
            preset.as_deref(),
            standards.as_deref(),
            css,
            &mut ctx,
        );
        drop(checkout);
        Ok(Buffer::from(res?))
    }

    /// Serializes this document to Pandoc JSON.
    #[napi]
    pub fn to_json(&self) -> Result<String> {
        let checkout = DocCheckout::acquire(&self.inner)?;
        let out = json::to_json(checkout.doc());
        drop(checkout);
        Ok(out)
    }

    /// Returns the number of top-level blocks in this document.
    #[napi]
    pub fn block_count(&self) -> Result<u32> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::new(Status::GenericFailure, "document lock was poisoned"))?;
        let doc = guard.as_ref().ok_or_else(doc_busy_error)?;
        Ok(doc.blocks.len() as u32)
    }

    /// Returns the document metadata as a plain JS object.
    #[napi]
    pub fn meta<'env>(&self, env: &'env Env) -> Result<Object<'env>> {
        let checkout = DocCheckout::acquire(&self.inner)?;
        let result = meta_to_js(env, &checkout.doc().meta);
        drop(checkout);
        result
    }

    /// Walks the Rust `Pandoc` AST in-process, ONLY converting AST nodes whose type name
    /// appears in `callbacks`, and applies returned edits atomically.
    ///
    /// No lock is held while callbacks execute; re-entrant calls on the same document fail
    /// immediately with a busy error. If any callback throws or returns invalid data, the
    /// document remains completely unchanged.
    #[napi]
    pub fn walk<'env>(
        &self,
        env: &'env Env,
        this: This<'env>,
        callbacks: Object<'env>,
    ) -> Result<This<'env>> {
        let mut checkout = DocCheckout::acquire(&self.inner)?;
        if let Some(updated) = walk_document_js(env, checkout.doc(), &callbacks)? {
            checkout.replace(updated);
        }
        drop(checkout);
        Ok(this)
    }

    /// Splits this document into RAG chunks directly from the in-memory AST.
    #[napi]
    pub fn chunks<'env>(&self, env: &'env Env, options: Option<Object<'_>>) -> Result<Array<'env>> {
        let max_tokens = extract_opt_usize(options.as_ref(), "maxTokens")?.unwrap_or(512);
        let overlap = extract_opt_usize(options.as_ref(), "overlapTokens")?
            .or(extract_opt_usize(options.as_ref(), "overlap")?)
            .unwrap_or(0);
        let clean = extract_opt_bool(options.as_ref(), "clean")?;
        let mut ctx = build_context(CompatMode::Native, None, BTreeMap::new())?;
        let checkout = DocCheckout::acquire(&self.inner)?;
        let res = chunk_doc(checkout.doc(), max_tokens, overlap, clean, &mut ctx);
        drop(checkout);
        chunks_to_js(env, &res?)
    }

    /// Lints this document directly from the in-memory AST.
    #[napi]
    pub fn lint<'env>(&self, env: &'env Env, options: Option<Object<'_>>) -> Result<Unknown<'env>> {
        let format =
            extract_opt_string(options.as_ref(), "format")?.unwrap_or_else(|| "json".to_owned());
        let mut ctx = build_context(CompatMode::Native, None, BTreeMap::new())?;
        let checkout = DocCheckout::acquire(&self.inner)?;
        let res = lint_doc(checkout.doc(), None, &format, &mut ctx);
        drop(checkout);
        lint_output_to_js(env, res?)
    }
}
