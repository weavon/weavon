//! Runs the conformance suite as a test, so that `cargo test`, coverage and
//! mutation tests see the behaviour of the whole program.

use std::path::Path;
use std::time::Duration;

#[test]
fn each_unit_of_the_baseline_passes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let weavon = Path::new(env!("CARGO_BIN_EXE_weavon"));
    let check = weavon_harness::check_baseline(&root, weavon, Duration::from_secs(600))
        .unwrap_or_else(|error| panic!("the harness did not run: {error}"));
    assert!(
        check.passes(),
        "{} of {} units pass.\nUnits of the baseline that do not pass:\n{}\nSkipped units:\n{}\nUnits without a current oracle result:\n{}\nUnits without a result:\n{}",
        check.passing,
        check.units,
        check.regressions.join("\n"),
        check.skipped.join("\n"),
        check.not_recorded.join("\n"),
        check.no_result.join("\n")
    );
    let without_pandoc =
        if std::env::var_os("WEAVON_ORACLE_PANDOC").is_some_and(|path| !path.is_empty()) {
            0
        } else {
            21
        };
    assert_eq!(
        check.without_oracle_data.len(),
        without_pandoc,
        "units that need data files of the oracle:\n{}",
        check.without_oracle_data.join("\n")
    );
    assert_eq!(
        check.unix_only, 128,
        "units that Windows does not run (LIM-270, issue #127)"
    );
}
