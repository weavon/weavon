//! Runs each file of `tests/cases` and compares the result with the output
//! of `etex`, which `tools/oracle.py` recorded. The variable
//! `WEAVON_TEX_CASES` names a different folder of cases.

use std::path::{Path, PathBuf};

#[allow(dead_code, reason = "the test does not use `main` of the example")]
#[path = "../examples/case.rs"]
mod case;

#[test]
fn each_case_gives_the_output_of_etex() {
    let folder = match std::env::var_os("WEAVON_TEX_CASES") {
        Some(folder) => PathBuf::from(folder),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases"),
    };
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .expect("the case folder is present")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".tex").map(str::to_owned))
        .collect();
    names.sort();
    assert!(!names.is_empty());
    let results = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut different = Vec::new();
    for name in names {
        let recorded = folder.join(format!("{name}.out"));
        let expected = std::fs::read_to_string(&recorded).expect("each case has a result");
        let found = case::result_of(&folder, &name).unwrap_or_else(|error| format!("{error}\n"));
        let result = results.join(format!("{name}.out"));
        std::fs::write(&result, &found).expect("the target folder is writable");
        if found != expected {
            different.push(format!("diff {} {}", recorded.display(), result.display()));
        }
    }
    assert!(
        different.is_empty(),
        "the engine and etex give different results:\n{}",
        different.join("\n")
    );
}
