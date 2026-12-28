//! Runs the conformance suite as a test, so that `cargo test`, coverage and
//! mutation tests see the behaviour of the whole program.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[test]
fn each_unit_of_the_baseline_passes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let weavon = std::env::var_os("WEAVON_CONFORMANCE_BIN")
        .filter(|path| !path.is_empty())
        .map_or_else(
            || PathBuf::from(env!("CARGO_BIN_EXE_weavon")),
            PathBuf::from,
        );
    let check = weavon_harness::check_baseline(&root, &weavon, Duration::from_secs(600))
        .unwrap_or_else(|error| panic!("the harness did not run: {error}"));
    println!(
        "{} of {} conformance units passed with {}",
        check.passing,
        check.units,
        weavon.display()
    );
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
    let with_pandoc = std::env::var_os("WEAVON_ORACLE_PANDOC").is_some_and(|path| !path.is_empty());
    let skipped_without_pandoc = if with_pandoc {
        Vec::new()
    } else {
        check.needs_oracle_data.clone()
    };
    assert_eq!(
        check.without_oracle_data, skipped_without_pandoc,
        "the units that did not run for lack of the data files of the oracle"
    );
    assert_eq!(
        check.unix_only, 128,
        "units that Windows does not run (LIM-270, issue #127)"
    );
}
