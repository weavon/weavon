//! Checks of one input against the output that the Pandoc oracle gives.

use crate::support::eval;

pub(crate) fn assert_ok(from: &str, input: &str, expected_native: &str) {
    let (code, stdout, stderr) = eval(from, input, false, false, &[]);
    assert_eq!(
        (code, stderr.as_str(), stdout.as_str()),
        (0, "", expected_native),
        "input: {input:?}"
    );
}

pub(crate) fn assert_err(from: &str, input: &str, expected_stderr: &str) {
    let (code, stdout, stderr) = eval(from, input, false, false, &[]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (64, "", expected_stderr),
        "input: {input:?}"
    );
}
