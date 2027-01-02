//! Errors of Lua that leave through Rust callbacks. An error is a `longjmp`,
//! which reads the unwind tables of each Rust frame on Windows.
//!
//! The expected values are the results of the oracle for the same filters.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, Error};
use weavon_lua::{FilterEnvironment, LuaFilter, apply_filter};

const CAUGHT: &str = r#"
local out = {}
local function note(name, ok, err)
  out[#out + 1] = ('%s: %s %s %s'):format(name, ok, type(err), tostring(err):match('^[^\n]*'))
end
-- Each level is a Rust callback that calls the next Lua function.
local function nest(depth, action)
  if depth == 0 then return action() end
  return pandoc.Para({pandoc.Str 'x'}):walk { Str = function() nest(depth - 1, action) end }
end
local function boom() error('boom', 0) end
function Pandoc(doc)
  note('lua', pcall(boom))
  note('callback', pcall(pandoc.Attr, 123))
  note('nested', pcall(nest, 1, boom))
  note('deep', pcall(nest, 12, boom))
  note('callback in nested', pcall(nest, 3, function() pandoc.Attr(123) end))
  note('xpcall', xpcall(nest, function(message) return 'handled ' .. tostring(message) end, 3, boom))
  note('coroutine', coroutine.resume(coroutine.create(function() nest(2, boom) end)))
  local caught = 0
  local function catch()
    if not pcall(nest, 3, boom) then caught = caught + 1 end
  end
  nest(3, catch)
  for _ = 1, 100 do catch() end
  out[#out + 1] = 'caught: ' .. caught
  doc.blocks = {pandoc.CodeBlock(table.concat(out, '\n'))}
  return doc
end
"#;

const UNCAUGHT: &str = r"
function Para(para)
  return para:walk { Str = function(text)
    return pandoc.Span(text):walk { Str = function() error('boom', 0) end }
  end }
end
";

fn filtered(source: &str) -> Result<Vec<Block>, Error> {
    let mut doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("x".into())])],
        ..Pandoc::default()
    };
    let filter = LuaFilter {
        path: "errors.lua",
        source: source.as_bytes(),
    };
    let environment = FilterEnvironment::new("json");
    apply_filter(&mut doc, &filter, &environment, &mut Context::pure())?;
    Ok(doc.blocks)
}

#[test]
fn a_lua_error_goes_through_rust_callbacks_to_the_nearest_handler() {
    let blocks = filtered(CAUGHT).unwrap();
    let [Block::CodeBlock(code)] = blocks.as_slice() else {
        panic!("the filter did not finish: {blocks:?}");
    };
    assert_eq!(
        code.1.lines().collect::<Vec<_>>(),
        [
            "lua: false string boom",
            "callback: false userdata Cannot create Attr from TypeNumber",
            "nested: false userdata boom",
            "deep: false userdata boom",
            "callback in nested: false userdata Cannot create Attr from TypeNumber",
            "xpcall: false string handled boom",
            "coroutine: false userdata boom",
            "caught: 101",
        ]
    );
}

#[test]
fn an_uncaught_nested_lua_error_ends_the_filter_and_the_next_filter_runs() {
    for _ in 0..3 {
        let error = filtered(UNCAUGHT).unwrap_err();
        assert_eq!(error.exit_code(), 83);
        assert!(
            error
                .to_string()
                .starts_with("Error running filter 'errors.lua':\nboom\n"),
            "{error}"
        );
        assert!(filtered(CAUGHT).is_ok());
    }
}
