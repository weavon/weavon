//! The C ABI gives the results of the Rust program for each file of
//! `tests/parity/`. `tools/make_address_fixtures.py` writes the files of
//! `tests/parity/addresses/`, and `tools/record_parity.py` records the results.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;

use weavon::document_tools::DEFAULT_TOKENS;
use weavon_ast::json::{JsonKind, JsonValue, parse_value, write_escaped_str};
use weavon_c::{
    WEAVON_ERR_INVALID_ARG, WEAVON_OK, WeavonResult, weavon_check, weavon_chunk_ex,
    weavon_document_options_default, weavon_extract, weavon_inspect, weavon_result_free,
};

const FIXTURES: [&str; 4] = ["notes.md", "page.html", "table.csv", "report.docx"];

fn parity_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity")
}

fn canonical(value: JsonValue<'_>) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: JsonValue<'_>, out: &mut String) {
    match value.kind() {
        JsonKind::Null => out.push_str("null"),
        JsonKind::Bool(flag) => out.push_str(if flag { "true" } else { "false" }),
        JsonKind::Number(text) => out.push_str(text),
        JsonKind::String(text) => write_escaped_str(out, text),
        JsonKind::Array => {
            out.push('[');
            for (index, item) in value.items().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        JsonKind::Object => {
            let mut entries: Vec<_> = value.entries().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_escaped_str(out, key);
                out.push(':');
                write_canonical(item, out);
            }
            out.push('}');
        }
    }
}

fn canonical_text(json: &str) -> String {
    canonical(parse_value(json, 128).unwrap().root())
}

#[allow(unsafe_code, reason = "reads and releases a result of the C ABI")]
fn take(mut result: WeavonResult) -> Result<String, String> {
    let error = (!result.error.is_null()).then(|| {
        // SAFETY: the error of a result is a C string of this library.
        unsafe { CStr::from_ptr(result.error) }
            .to_string_lossy()
            .into_owned()
    });
    if let Some(error) = error {
        assert_eq!(result.status, WEAVON_ERR_INVALID_ARG, "{error}");
        // SAFETY: the result came from this library and is released once.
        unsafe { weavon_result_free(&raw mut result) };
        return Err(error);
    }
    assert_eq!(result.status, WEAVON_OK);
    // SAFETY: a successful result holds `len` bytes.
    let bytes = unsafe { std::slice::from_raw_parts(result.data, result.len) };
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    // SAFETY: the result came from this library and is released once.
    unsafe { weavon_result_free(&raw mut result) };
    Ok(text)
}

#[allow(unsafe_code, reason = "calls the C ABI of `weavon-c`")]
fn results(
    fixture: &str,
    address: &str,
    max_tokens: usize,
    overlap: usize,
) -> Vec<(&'static str, String)> {
    let input = std::fs::read(parity_dir().join(fixture)).unwrap();
    let source = CString::new(fixture).unwrap();
    let address = CString::new(address).unwrap();
    let mut options = weavon_document_options_default();
    options.source = source.as_ptr();
    let (data, len) = (input.as_ptr(), input.len());
    // SAFETY: the pointers come from a live buffer, live C strings and live options.
    unsafe {
        let chunks = take(weavon_chunk_ex(data, len, max_tokens, overlap, &options)).unwrap();
        vec![
            (
                "inspect",
                take(weavon_inspect(data, len, &options)).unwrap(),
            ),
            (
                "extract",
                take(weavon_extract(
                    data,
                    len,
                    ptr::null(),
                    DEFAULT_TOKENS,
                    0,
                    &options,
                ))
                .unwrap(),
            ),
            (
                "extract_address",
                take(weavon_extract(
                    data,
                    len,
                    address.as_ptr(),
                    DEFAULT_TOKENS,
                    0,
                    &options,
                ))
                .unwrap(),
            ),
            ("check", take(weavon_check(data, len, &options)).unwrap()),
            (
                "chunks",
                format!("[{}]", chunks.lines().collect::<Vec<_>>().join(",")),
            ),
        ]
    }
}

fn number(value: JsonValue<'_>) -> usize {
    let text = match value.kind() {
        JsonKind::Number(text) => Some(text),
        _ => None,
    };
    text.unwrap().parse().unwrap()
}

fn expected(name: &str) -> String {
    let path = parity_dir().join("expected").join(format!("{name}.json"));
    let version = format!("weavon-{}/", weavon::WEAVON_VERSION);
    std::fs::read_to_string(path)
        .unwrap()
        .replace("weavon-VERSION/", &version)
}

#[test]
fn the_c_abi_gives_the_results_of_the_rust_program() {
    for fixture in FIXTURES {
        let expected = expected(fixture);
        let tape = parse_value(&expected, 128).unwrap();
        let root = tape.root();
        let address = root.lookup("address").unwrap().as_str().unwrap();
        let options = root.lookup("chunk_options").unwrap();
        let max_tokens = number(options.lookup("max_tokens").unwrap());
        let overlap = number(options.lookup("overlap_tokens").unwrap());
        for (member, actual) in results(fixture, address, max_tokens, overlap) {
            assert_eq!(
                canonical_text(&actual),
                canonical(root.lookup(member).unwrap()),
                "{fixture} {member} differs; after an intended change, run crates/weavon-c/tools/record_parity.py"
            );
        }
    }
}

#[test]
#[allow(unsafe_code, reason = "calls the C ABI of `weavon-c`")]
fn the_c_abi_gives_the_result_of_the_rust_program_for_each_address() {
    let expected = expected("addresses");
    let tape = parse_value(&expected, 128).unwrap();
    for (fixture, expected) in tape.root().entries() {
        let source = format!("addresses/{fixture}");
        let input = std::fs::read(parity_dir().join(&source)).unwrap();
        let source = CString::new(source).unwrap();
        let mut options = weavon_document_options_default();
        options.source = source.as_ptr();
        let (data, len) = (input.as_ptr(), input.len());
        // SAFETY: the pointers come from a live buffer, a live C string and live options.
        let inspected = take(unsafe { weavon_inspect(data, len, &options) }).unwrap();
        assert_eq!(
            canonical_text(&inspected),
            canonical(expected.lookup("inspect").unwrap()),
            "{fixture}"
        );
        for (address, expected) in expected.lookup("read").unwrap().entries() {
            let wanted = CString::new(address).unwrap();
            // SAFETY: the pointers come from a live buffer, live C strings and live options.
            let read = take(unsafe {
                weavon_extract(data, len, wanted.as_ptr(), DEFAULT_TOKENS, 0, &options)
            });
            match expected.lookup("error") {
                Some(error) => {
                    assert_eq!(read.unwrap_err(), error.as_str().unwrap(), "{fixture}");
                }
                None => assert_eq!(
                    canonical_text(&read.unwrap()),
                    canonical(expected),
                    "{fixture} {address}"
                ),
            }
        }
    }
}
