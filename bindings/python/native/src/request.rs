use pyo3::prelude::*;
use pyo3::types::PyBytes;

use weavon_wasm::api::{self, CODE_INVALID_ARG, Operation, WasmOutput};

use weavon_wasm::session::Session;

use crate::engine::{MAX_NESTING_DEPTH, to_py_err};
use crate::host::{HostCalls, run};

#[pyfunction]
pub fn request<'py>(
    py: Python<'py>,
    operation: &str,
    body: &[u8],
    parts: Vec<(String, Bound<'py, PyBytes>)>,
    call: HostCalls,
) -> PyResult<Bound<'py, PyBytes>> {
    let invalid = |message: &str| to_py_err(py, &WasmOutput::error(CODE_INVALID_ARG, message));
    let operation = Operation::from_name(operation)
        .ok_or_else(|| invalid(&format!("unknown operation \"{operation}\".")))?;
    let parts: Vec<(String, &[u8])> = parts
        .iter()
        .map(|(name, value)| (name.clone(), value.as_bytes()))
        .collect();
    let mut session = Session::library(MAX_NESTING_DEPTH);
    let body = api::copy_request(operation, body, &parts, &mut session)
        .map_err(|error| to_py_err(py, &error))?;
    let output = run(py, call, session, move |session| {
        let output = api::run(operation, &body, session);
        if output.is_ok() {
            Ok(output)
        } else {
            Err(output)
        }
    })?;
    Ok(PyBytes::new(py, &output.data))
}
