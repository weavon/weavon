//! The function `request`, which runs the operations of `weavon_wasm::api`.
//! `run_native` in `_request.py` calls it.

use pyo3::prelude::*;
use pyo3::types::PyBytes;

use weavon_core::Limits;
use weavon_wasm::api::{self, CODE_INVALID_ARG, Operation, WasmOutput};

use crate::engine::to_py_err;
use crate::host::{Call, run};

/// Runs an operation on the JSON request `body` and returns its output.
/// `parts` has the binary inputs by name.
#[pyfunction]
pub fn request<'py>(
    py: Python<'py>,
    operation: &str,
    body: &[u8],
    parts: Vec<(String, Bound<'py, PyBytes>)>,
    call: Call,
) -> PyResult<Bound<'py, PyBytes>> {
    let invalid = |message: &str| to_py_err(py, &WasmOutput::error(CODE_INVALID_ARG, message));
    let operation = Operation::from_name(operation)
        .ok_or_else(|| invalid(&format!("unknown operation \"{operation}\".")))?;
    let limit = Limits::restricted().max_input_size;
    if let Some((name, _)) = parts
        .iter()
        .find(|(_, value)| value.as_bytes().len() as u64 > limit)
    {
        return Err(invalid(&format!(
            "{name} is larger than the limit of {limit} bytes."
        )));
    }
    let parts = parts
        .into_iter()
        .map(|(name, value)| (name, value.as_bytes().to_vec()))
        .collect();
    let body = body.to_vec();
    let output = run(py, call, move |mut session| {
        session.parts = parts;
        let output = api::run(operation, &body, session);
        if output.is_ok() {
            Ok(output)
        } else {
            Err(output)
        }
    })?;
    Ok(PyBytes::new(py, &output.data))
}
