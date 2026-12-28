//! On Windows, the functions of `pandoc.path` in a Lua filter give the results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
//! The cases normalize.p54, directory.p82 and make_relative.q03 come from `crates/weavon-lua/tests/data/path-windows.tsv`.

#![cfg(all(windows, feature = "lua"))]
#![allow(
    clippy::expect_used,
    reason = "a broken fixture of the test stops the test"
)]

use std::process::Command;

const FILTER: &str = r"local path = pandoc.path
local lines = {
  path.separator .. path.search_path_separator,
  path.normalize([[C:\\dir]]),
  path.directory([[\\?\UNC\s\h]]),
  path.make_relative([[C:\a\b]], [[c:\A]]),
}
function Pandoc()
  return pandoc.Pandoc{pandoc.CodeBlock(table.concat(lines, '\n'))}
end
";

#[test]
fn normalize_p54_directory_p82_make_relative_q03_a_filter_gets_the_windows_results() {
    let dir = std::env::temp_dir().join(format!("weavon-lua-path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the work folder");
    std::fs::write(dir.join("path.lua"), FILTER).expect("write the filter");
    std::fs::write(dir.join("in.md"), "x\n").expect("write the input");

    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&dir)
        .env("WEAVON_COMPAT", "pandoc-3.14")
        .args(["--lua-filter=path.lua", "-t", "plain", "in.md"])
        .output()
        .expect("run weavon");
    let _ = std::fs::remove_dir_all(&dir);

    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
    assert_eq!(
        lines,
        [r"\;", r"C:\dir", r"\\?\UNC\s\h", "b"],
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
