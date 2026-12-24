#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

mod archives;
mod credentials;
mod damaged;
mod discovery;
mod records;

use weavon_plugin_kit::testing::canonical_outline;
use weavon_plugin_sdk::run_on_bytes;

fn convert(input: &[u8]) -> String {
    let run = run_on_bytes(crate::run, input);
    assert_eq!(run.status, 0, "the plugin fails");
    canonical_outline(&run.output)
}

/// The rows of the findings table, or an empty text.
fn findings(outline: &str) -> String {
    let start = outline.find("th: Result | Item | Text\n");
    let table = start.map_or("", |start| &outline[start..]);
    let rows = table.lines().skip(1);
    let rows: Vec<&str> = rows.map_while(|line| line.strip_prefix("td: ")).collect();
    rows.join("\n")
}

/// The value of a term of the first definition list.
fn fact<'o>(outline: &'o str, name: &str) -> Option<&'o str> {
    let mut lines = outline.lines();
    lines.find(|line| line.strip_prefix("term: ") == Some(name))?;
    lines.next()?.strip_prefix(": plain: ")
}
