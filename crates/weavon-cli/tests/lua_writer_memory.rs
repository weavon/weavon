//! Each test file is a separate program, so the peak of the children of this
//! program is the peak of the largest conversion.
#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed program start stops the test"
)]

mod child_peak;

use std::process::{Command, Stdio};

use child_peak::peak_of_children;

const WRITER: &str = r#"
function Writer(doc, opts)
  for i = 1, tonumber(os.getenv("LOOPS")) do
    local d = pandoc.layout.concat({
      pandoc.layout.literal("a"), pandoc.layout.space, pandoc.layout.literal("b"),
    })
    if i % 1000 == 0 then collectgarbage() end
  end
  return "done\n"
end
"#;

fn run_writer(folder: &std::path::Path, loops: usize) {
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(folder)
        .args(["-f", "markdown", "-t", "writer.lua", "input.md"])
        .env("LOOPS", loops.to_string())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"done\n");
}

#[test]
fn a_lua_writer_frees_the_layout_documents_that_it_drops() {
    let folder =
        std::env::temp_dir().join(format!("weavon-lua-writer-memory-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("writer.lua"), WRITER).unwrap();
    std::fs::write(folder.join("input.md"), "text\n").unwrap();
    run_writer(&folder, 1_000);
    let limit = peak_of_children() / 2 * 3;
    run_writer(&folder, 150_000);
    let peak = peak_of_children();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(
        peak < limit,
        "peak {} MiB, limit {} MiB",
        peak >> 20,
        limit >> 20
    );
}
