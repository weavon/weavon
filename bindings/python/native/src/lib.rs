//! The PyO3 native extension of the `weavon` Python package (`weavon._native`).
//!
//! The Python modules check the arguments, so the functions here take plain
//! values and are private to the package.

mod ast_bridge;
mod engine;
mod host;
mod request;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use weavon_ast::{Pandoc, drop_deep, json};
use weavon_core::{CompatMode, Context, Output};
use weavon_wasm::api::{CODE_CONVERT, WasmOutput, catch_panic};
use weavon_wasm::session::Session;

use crate::ast_bridge::{
    chunks_to_py, diagnostics_to_py, json_value_to_py, meta_to_py, walk_document_py,
};
use crate::engine::{
    EngineError, LintOutput, ParseOpts, chunk_doc, lint_doc, parse_compat, parse_document,
    parse_math, render_document, render_pdf, to_py_err,
};
use crate::host::Call;

const DOC_BUSY_MSG: &str = "Document is busy (active operation or walk in progress)";

fn convert_error(message: &str) -> EngineError {
    WasmOutput::error(CODE_CONVERT, message)
}

/// Runs `work` with the GIL and returns a panic in it as an exception.
fn catch_py_panic<T>(py: Python<'_>, work: impl FnOnce() -> PyResult<T>) -> PyResult<T> {
    catch_panic(|| Ok(work())).unwrap_or_else(|error| Err(to_py_err(py, &error)))
}

/// A document tree that does not use recursion to free its nodes.
struct Tree(Pandoc);

impl Drop for Tree {
    fn drop(&mut self) {
        drop_deep(std::mem::take(&mut self.0));
    }
}

struct Slot {
    tree: Arc<Tree>,
    busy: bool,
}

/// Keeps a document busy during one call. No lock is held during the call. A
/// thread that a stopped call leaves has its own reference to the tree, so the
/// next call can start.
struct Checkout<'a> {
    slot: &'a Mutex<Slot>,
    tree: Arc<Tree>,
}

impl<'a> Checkout<'a> {
    fn acquire(slot: &'a Mutex<Slot>) -> Result<Self, EngineError> {
        let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.busy {
            return Err(convert_error(DOC_BUSY_MSG));
        }
        guard.busy = true;
        let tree = Arc::clone(&guard.tree);
        Ok(Self { slot, tree })
    }

    fn doc(&self) -> &Pandoc {
        &self.tree.0
    }

    fn replace(&self, updated: Pandoc) {
        let mut guard = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        guard.tree = Arc::new(Tree(updated));
    }
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        let mut guard = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        guard.busy = false;
    }
}

/// Cooperative cancellation token for in-flight Weavon conversions.
#[pyclass(subclass)]
#[derive(Clone)]
pub struct CancelToken {
    inner: weavon_core::CancelToken,
}

#[pymethods]
impl CancelToken {
    #[new]
    fn new() -> Self {
        Self {
            inner: weavon_core::CancelToken::new(),
        }
    }

    /// Signals cancellation. All operations sharing this token stop at their next checkpoint.
    fn cancel(&self) {
        self.inner.cancel();
    }

    /// Returns `True` after `cancel()` has been called.
    fn is_cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }
}

/// A document in memory. Its tree stays in Rust.
#[pyclass]
pub struct Document {
    slot: Mutex<Slot>,
}

fn output_to_py(py: Python<'_>, output: Output) -> PyResult<Py<PyAny>> {
    match output {
        Output::Text(text) => Ok(text.as_str().into_pyobject(py)?.into_any().unbind()),
        Output::Binary(bytes) => Ok(PyBytes::new(py, &bytes).into_any().unbind()),
    }
}

fn lint_output_to_py(py: Python<'_>, out: LintOutput) -> PyResult<Py<PyAny>> {
    match out {
        LintOutput::Diagnostics(findings, sources) => {
            Ok(diagnostics_to_py(py, &findings, &sources)?
                .into_any()
                .unbind())
        }
        LintOutput::SarifJson(text) => {
            let val: serde_json::Value = serde_json::from_str(&text)
                .map_err(|error| to_py_err(py, &convert_error(&error.to_string())))?;
            Ok(json_value_to_py(py, &val)?.unbind())
        }
        LintOutput::Human(text) => Ok(text.into_pyobject(py)?.into_any().unbind()),
    }
}

#[pymethods]
impl Document {
    /// Parses text or binary data into an in-memory Rust `Pandoc` AST.
    #[staticmethod]
    #[allow(
        clippy::too_many_arguments,
        reason = "each argument is one keyword of `Document.parse`"
    )]
    fn parse(
        py: Python<'_>,
        data: &[u8],
        from_format: Option<String>,
        compat: &str,
        standalone: bool,
        main_content: bool,
        clean: bool,
        base_url: Option<String>,
        call: Call,
    ) -> PyResult<Self> {
        let mode = parse_compat(compat).map_err(|error| to_py_err(py, &error))?;
        let input = data.to_vec();
        let doc = host::run(py, call, move |mut session| {
            let options = ParseOpts {
                from: from_format,
                compat: mode,
                standalone,
                main_content,
                clean,
                base_url,
                enable_include: session.hooks.read_file.is_some(),
            };
            let mut context = session.context(mode, None, BTreeMap::new());
            parse_document(&input, &options, &mut context)
        })?;
        Ok(Document {
            slot: Mutex::new(Slot {
                tree: Arc::new(Tree(doc)),
                busy: false,
            }),
        })
    }

    /// Renders this document into the format `to` as `str` or `bytes`.
    #[allow(
        clippy::too_many_arguments,
        reason = "each argument is one keyword of `Document.to_format`"
    )]
    fn to_format(
        &self,
        py: Python<'_>,
        to: String,
        compat: &str,
        standalone: bool,
        math: Option<&str>,
        toc: bool,
        call: Call,
    ) -> PyResult<Py<PyAny>> {
        let settings = parse_compat(compat).and_then(|mode| Ok((mode, parse_math(math, mode)?)));
        let (mode, math) = settings.map_err(|error| to_py_err(py, &error))?;
        let output = self.with_doc(py, call, mode, move |doc, context| {
            render_document(doc, &to, mode, standalone, math, toc, context)
        })?;
        output_to_py(py, output)
    }

    /// Renders this document to PDF bytes with the embedded PDF engine.
    fn to_pdf<'py>(
        &self,
        py: Python<'py>,
        preset: Option<String>,
        standards: Option<Vec<String>>,
        css: Option<String>,
        call: Call,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self.with_doc(py, call, CompatMode::Native, move |doc, context| {
            render_pdf(doc, preset.as_deref(), standards.as_deref(), css, context)
        })?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// Serializes this document to Pandoc JSON text.
    fn to_json(&self, py: Python<'_>) -> PyResult<String> {
        let checkout = self.checkout(py)?;
        py.detach(|| catch_panic(|| Ok(json::to_json(checkout.doc()))))
            .map_err(|error| to_py_err(py, &error))
    }

    /// Returns the number of top-level blocks in the document.
    fn blocks_len(&self, py: Python<'_>) -> PyResult<usize> {
        Ok(self.checkout(py)?.doc().blocks.len())
    }

    /// Returns the document metadata as a Python `dict`.
    fn meta<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        catch_py_panic(py, || meta_to_py(py, &self.checkout(py)?.doc().meta))
    }

    /// Walks the Rust `Pandoc` AST in-process, converting ONLY matching node types
    /// from `callbacks` into lightweight Python dicts and applying edits atomically.
    ///
    /// No lock is held while callbacks execute; re-entrant operations on the same
    /// document fail immediately with a busy error. If any callback raises or returns
    /// invalid data, the document remains completely unchanged.
    fn walk(
        slf: PyRef<'_, Self>,
        py: Python<'_>,
        callbacks: &Bound<'_, PyDict>,
    ) -> PyResult<Py<Self>> {
        catch_py_panic(py, || {
            let checkout = slf.checkout(py)?;
            if let Some(updated) = walk_document_py(py, checkout.doc(), callbacks)? {
                checkout.replace(updated);
            }
            drop(checkout);
            Ok(slf.into())
        })
    }

    /// Splits this document into chunks for retrieval.
    fn chunks<'py>(
        &self,
        py: Python<'py>,
        max_tokens: usize,
        overlap: usize,
        clean: bool,
        call: Call,
    ) -> PyResult<Bound<'py, PyList>> {
        let chunks = self.with_doc(py, call, CompatMode::Native, move |doc, context| {
            chunk_doc(doc, max_tokens, overlap, clean, context)
        })?;
        chunks_to_py(py, &chunks)
    }

    /// Lints this document.
    fn lint(&self, py: Python<'_>, format: String, call: Call) -> PyResult<Py<PyAny>> {
        let output = self.with_doc(py, call, CompatMode::Native, move |doc, context| {
            lint_doc(doc, &format, context)
        })?;
        lint_output_to_py(py, output)
    }
}

impl Document {
    fn checkout(&self, py: Python<'_>) -> PyResult<Checkout<'_>> {
        Checkout::acquire(&self.slot).map_err(|error| to_py_err(py, &error))
    }

    /// Runs `work` on the document without the GIL.
    fn with_doc<T: Send + 'static>(
        &self,
        py: Python<'_>,
        call: Call,
        mode: CompatMode,
        work: impl FnOnce(&Pandoc, &mut Context) -> Result<T, EngineError> + Send + 'static,
    ) -> PyResult<T> {
        let checkout = self.checkout(py)?;
        let tree = Arc::clone(&checkout.tree);
        host::run(py, call, move |mut session: Session| {
            let mut context = session.context(mode, None, BTreeMap::new());
            work(&tree.0, &mut context)
        })
    }
}

/// Returns the Weavon version string.
#[pyfunction]
fn version() -> &'static str {
    weavon::WEAVON_VERSION
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<CancelToken>()?;
    m.add_class::<Document>()?;
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(request::request, m)?)?;
    Ok(())
}
