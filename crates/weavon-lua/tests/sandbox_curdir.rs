//! What a Lua filter gets under `--sandbox`. Native mode hides the `curdir`
//! writer variable, and compat mode keeps it, as the oracle does. A reader that
//! `pandoc.read` starts is in the sandbox too.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

mod support;

use std::process::Command;
use std::sync::Arc;

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{
    CompatMode, Context, PureHost, Reader, ReaderOptions, Result, Sources, TextReader,
};
use weavon_lua::{FilterEnvironment, LuaFilter, Mode, apply_filter};

const FILTER: &str = r#"
function Pandoc()
  local curdir = PANDOC_WRITER_OPTIONS.variables.curdir
  return pandoc.Pandoc{pandoc.Plain{pandoc.Str(tostring(curdir))}}
end
"#;

fn printed_curdir(environment: &FilterEnvironment, compat: CompatMode) -> String {
    let filter = LuaFilter {
        path: "curdir.lua",
        source: FILTER.as_bytes(),
    };
    let mut doc = Pandoc::default();
    let mut context = Context::pure().with_compat(compat);
    apply_filter(&mut doc, &filter, environment, &mut context).unwrap();
    match doc.blocks.as_slice() {
        [Block::Plain(inlines)] => match inlines.as_slice() {
            [Inline::Str(text)] => text.to_string(),
            other => panic!("unexpected inlines: {other:?}"),
        },
        other => panic!("unexpected blocks: {other:?}"),
    }
}

fn oracle_curdir() -> Option<String> {
    let pandoc = std::env::var_os("WEAVON_ORACLE_PANDOC")?;
    let directory = support::TempDir::new();
    let path = directory.path().join("curdir.lua");
    std::fs::write(&path, FILTER).unwrap();
    let output = Command::new(pandoc)
        .args(["--sandbox", "-f", "markdown", "-t", "plain", "--wrap=none"])
        .arg("--lua-filter")
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    Some(String::from_utf8(output.stdout).unwrap().trim_end().into())
}

#[test]
fn sandbox_hides_curdir() {
    let environment = FilterEnvironment::sandboxed("plain");
    assert_eq!(printed_curdir(&environment, CompatMode::Native), "nil");
}

#[test]
fn compat_sandbox_keeps_the_curdir_of_pandoc() {
    let working_directory = std::env::current_dir().unwrap().display().to_string();
    let mut environment = FilterEnvironment::new("plain");
    environment.sandbox = true;
    let got = printed_curdir(&environment, CompatMode::Pandoc3_14);
    assert_eq!(got, working_directory);
    if let Some(expected) = oracle_curdir() {
        assert_eq!(got, expected);
    }
}

struct SandboxReader;

impl TextReader for SandboxReader {
    fn read(&self, _: &Sources, _: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
        let is_sandboxed = Inline::Str(context.is_sandboxed().to_string().into());
        Ok(Pandoc {
            blocks: vec![Block::Plain(vec![is_sandboxed])],
            ..Pandoc::default()
        })
    }
}

#[test]
fn a_nested_read_keeps_the_sandbox_of_the_conversion() {
    let mut environment = FilterEnvironment::new("plain");
    environment.readers = |_| Some(Reader::Text(Arc::new(SandboxReader)));
    for mode in [Mode::Full, Mode::Restricted] {
        environment.mode = mode;
        for read_env in ["", ", nil, {['a.md'] = 'a'}"] {
            for sandboxed in [true, false] {
                let filter =
                    format!("function Pandoc() return pandoc.read('x', 'markdown'{read_env}) end");
                let filter = LuaFilter {
                    path: "read.lua",
                    source: filter.as_bytes(),
                };
                let host = PureHost::default().with_sandboxed(sandboxed);
                let mut context = Context::new(host.boxed());
                let mut doc = Pandoc::default();
                apply_filter(&mut doc, &filter, &environment, &mut context).unwrap();
                let expected = Block::Plain(vec![Inline::Str(sandboxed.to_string().into())]);
                assert_eq!(doc.blocks, [expected], "{mode:?}{read_env}");
            }
        }
    }
}
