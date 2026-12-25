use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use mlua::{Lua, Table};
use weavon_ast::{Block, Inline, Pandoc, Text};
use weavon_core::{Context, Host, LogMessage, StandardStream};

use super::{binary_chunk, environment, eval};
use crate::filter::{Globals, in_scope, new_state};
use crate::{
    LuaFilter, LuaRuntime, Mode, apply_filter, enable_thread_pool, pool_stats, reset_pool_stats,
};

const PROMISE_MODES: [Mode; 2] = [Mode::Restricted, Mode::Sandboxed];

fn filter_state(mode: Mode) -> LuaRuntime {
    let mut environment = environment();
    environment.mode = mode;
    let globals = Globals {
        format: Some("json"),
        script_file: Some("promise.lua"),
        options: true,
    };
    new_state(&environment, globals, &Context::pure().limits).unwrap()
}

fn in_filter<T>(mode: Mode, body: impl FnOnce(&Lua) -> mlua::Result<T>) -> T {
    let runtime = filter_state(mode);
    let mut environment = environment();
    environment.mode = mode;
    in_scope(&runtime, &environment, &mut Context::pure(), |cx| {
        Ok(body(cx.lua)?)
    })
    .unwrap()
}

const LIST_FUNCTIONS: &str = r#"
local seen, paths = { [_G] = true }, {}
local queue, head = { { _G, '_G' } }, 1
local function add(value, path)
  if type(value) == 'table' and not seen[value] then
    seen[value] = true
    queue[#queue + 1] = { value, path }
  end
end
local function label(key)
  if type(key) == 'string' then return '.' .. key end
  if math.type(key) == 'integer' then return '[' .. key .. ']' end
  return '[' .. type(key) .. ']'
end
add(getmetatable(''), '<string>')
while queue[head] do
  local t, path = queue[head][1], queue[head][2]
  head = head + 1
  local keys = {}
  for key in next, t do keys[#keys + 1] = key end
  table.sort(keys, function(a, b) return label(a) < label(b) end)
  for _, key in ipairs(keys) do
    local value = rawget(t, key)
    if type(value) == 'function' then
      paths[#paths + 1] = path .. label(key)
    else
      add(value, path .. label(key))
    end
    if type(key) == 'function' then
      paths[#paths + 1] = path .. '[key]'
    else
      add(key, path .. '[key]')
    end
  end
  add(getmetatable(t), path .. '<mt>')
end
table.sort(paths)
return table.concat(paths, '\n')
"#;

fn allow_list(mode: Mode) -> BTreeSet<&'static str> {
    let text = match mode {
        Mode::Restricted => include_str!("promise_restricted.txt"),
        _ => include_str!("promise_sandboxed.txt"),
    };
    text.lines()
        .map(|line| line.split('#').next().map_or("", str::trim))
        .filter(|path| !path.is_empty())
        .collect()
}

#[test]
fn a_script_of_a_restricted_mode_reaches_only_the_functions_of_the_allow_list() {
    let mut differences = String::new();
    for mode in PROMISE_MODES {
        let listed: String = in_filter(mode, |lua| lua.load(LIST_FUNCTIONS).eval());
        let reached: BTreeSet<&str> = listed.lines().collect();
        let allowed = allow_list(mode);
        for path in reached.difference(&allowed) {
            differences.push_str(&format!(
                "{mode:?} reaches {path}, which is not in the allow list\n"
            ));
        }
        for path in allowed.difference(&reached) {
            differences.push_str(&format!(
                "{mode:?} does not reach {path} of the allow list\n"
            ));
        }
    }
    assert!(differences.is_empty(), "{differences}");
}

const MAKE_USERDATA: &str = r#"
local re = rawget(_G, 're') or require('re')
local doc = pandoc.Pandoc({ pandoc.Header(1, 'a'), pandoc.Para('b') })
local chunked = pandoc.structure.split_into_chunks(doc)
KEEP = {
  lpeg.C(lpeg.P'a'), re.compile('{[a-z]+}'), lpeg.P'a' / 'b', lpeg.Ct(lpeg.C(1)^0),
  pandoc.template.compile('$x$'),
  pandoc.zip.Archive(), pandoc.zip.Entry('a.txt', 'a'),
  pandoc.layout.literal('a'),
  chunked, chunked.chunks[1],
  pandoc.SimpleTable('', {}, {}, {}, {}),
  pandoc.ReaderOptions{}, pandoc.WriterOptions{},
  pandoc.log.silence(function() pandoc.log.warn('a') end)[1],
  select(2, pcall(pandoc.read, 'a', 'no-such-format')),
  SOURCES[1],
}
for _, p in ipairs(KEEP) do
  if lpeg.type(p) == 'pattern' then p:match('abc') end
end
local types = {}
for _, value in ipairs(KEEP) do types[#types + 1] = type(value) end
return table.concat(types, ' ')
"#;

const WALK_REGISTRY: &str = r#"
local debug = ...
local pattern_mt = debug.getmetatable(lpeg.P(0))
local function walk()
  local registry = debug.getregistry()
  local seen, stack, problems = { [registry] = true }, { registry }, {}
  local function push(value)
    local kind = type(value)
    if (kind == 'table' or kind == 'function' or kind == 'userdata' or kind == 'thread')
        and not seen[value] then
      seen[value] = true
      stack[#stack + 1] = value
    end
  end
  push(coroutine.running())
  local walked, names = 0, {}
  while #stack > 0 do
    local value = table.remove(stack)
    walked = walked + 1
    local kind = type(value)
    if kind == 'table' then
      for key, item in next, value do push(key) push(item) end
    elseif kind == 'function' then
      for i = 1, 255 do
        local name, item = debug.getupvalue(value, i)
        if name == nil then break end
        push(item)
      end
    elseif kind == 'thread' then
      local level = 0
      while debug.getinfo(value, level, 'l') do
        for i = 1, 255 do
          local name, item = debug.getlocal(value, level, i)
          if name == nil then break end
          local mt = type(item) == 'userdata' and debug.getmetatable(item)
          if mt then
            local gc = rawget(mt, '__gc') ~= nil and ' gc' or ''
            names['stack ' .. tostring(rawget(mt, '__name')) .. gc] = true
          end
          push(item)
        end
        level = level + 1
      end
    else
      local mt = debug.getmetatable(value)
      if mt ~= nil then names[tostring(rawget(mt, '__name'))] = true end
      if mt ~= nil and getmetatable(value) == mt then
        problems[#problems + 1] = 'open metatable: ' .. tostring(rawget(mt, '__name'))
      end
      for n = 1, 8 do
        local item, present = debug.getuservalue(value, n)
        if not present then break end
        if n == 1 and item == pattern_mt and lpeg.type(value) == 'pattern' then
          problems[#problems + 1] = 'a pattern has the pattern metatable as user value 1'
        end
        push(item)
      end
    end
    push(debug.getmetatable(value))
  end
  local seen_names = {}
  for name in next, names do seen_names[#seen_names + 1] = name end
  table.sort(seen_names)
  return (walked > 1000 and 'walked' or 'walked ' .. walked) .. '\n' .. table.concat(problems, '\n'),
    table.concat(seen_names, ' ')
end
local report, names
local inside = lpeg.Cmt(lpeg.P(0), function() report, names = walk() return true end)
assert((lpeg.C(1)^40 * inside):match(('a'):rep(40)))
return report, names
"#;

const WALKED_TYPES: &str = "Chunk ChunkedDoc Doc LogMessage PandocError ReaderOptions \
    ReaderOptions (read-only) SimpleTable Source Template Version WriterOptions lpeg-pattern \
    nil stack lpeg-pattern zip.Archive zip.Entry";

#[test]
fn no_userdata_of_a_restricted_mode_has_an_open_metatable() {
    for mode in PROMISE_MODES {
        let (types, report, names) = in_filter(mode, |lua| {
            let sources = weavon_core::Sources(vec![weavon_core::Source {
                name: Text::from("a.txt"),
                text: Text::from("a"),
            }]);
            lua.globals()
                .set("SOURCES", crate::source::push_sources(lua, &sources)?)?;
            let types: String = lua.load(MAKE_USERDATA).eval()?;
            let debug: Table = crate::bridge::debug_library(lua)?;
            let (report, names): (String, String) = lua.load(WALK_REGISTRY).call(debug)?;
            Ok((types, report, names))
        });
        assert!(
            types.split(' ').all(|kind| kind == "userdata") && types.split(' ').count() == 16,
            "{mode:?}: {types}"
        );
        assert_eq!(report, "walked\n", "{mode:?}");
        assert_eq!(names, WALKED_TYPES, "{mode:?}");
    }
}

#[test]
fn a_script_of_a_restricted_mode_cannot_load_a_binary_chunk() {
    let chunk = binary_chunk("return 42");
    for mode in PROMISE_MODES {
        let runtime = filter_state(mode);
        let lua = runtime.lua();
        lua.globals()
            .set("CHUNK", lua.create_string(&chunk).unwrap())
            .unwrap();
        let result = eval(
            &runtime,
            r"
            local function from_reader(...)
              local parts, i = { CHUNK:sub(1, 1), CHUNK:sub(2) }, 0
              return load(function() i = i + 1 return parts[i] end, ...)
            end
            local lines = { 'dump ' .. type(string.dump) }
            for _, case in ipairs {
              { 'string', function() return load(CHUNK) end },
              { 'string b', function() return load(CHUNK, 'chunk', 'b') end },
              { 'reader', function() return from_reader() end },
              { 'reader b', function() return from_reader('chunk', 'b') end },
            } do
              local f, message = case[2]()
              lines[#lines + 1] = case[1] .. ' ' .. type(f) .. ' ' .. tostring(message)
            end
            return table.concat(lines, '\n')
            ",
        );
        assert_eq!(
            result,
            "dump nil\n\
             string nil attempt to load a binary chunk (mode is 't')\n\
             string b nil attempt to load a binary chunk (mode is 't')\n\
             reader nil attempt to load a binary chunk (mode is 't')\n\
             reader b nil attempt to load a binary chunk (mode is '')",
            "{mode:?}"
        );
    }
}

#[test]
fn init_lua_of_a_restricted_mode_cannot_be_a_binary_chunk() {
    let filter = LuaFilter {
        path: "init_binary.lua",
        source: br"
        function Pandoc(doc)
          return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(tostring(INIT_RAN)) }) })
        end",
    };
    let mut environment = environment();
    environment.init = Some(Arc::from(binary_chunk("INIT_RAN = true")));
    let mut doc = Pandoc::default();
    apply_filter(&mut doc, &filter, &environment, &mut Context::pure()).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str(Text::from("true"))])]
    );
    for mode in PROMISE_MODES {
        environment.mode = mode;
        let error = apply_filter(
            &mut Pandoc::default(),
            &filter,
            &environment,
            &mut Context::pure(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("Couldn't load 'init.lua'")
                && error.contains("attempt to load a binary chunk (mode is 't')"),
            "{mode:?}: {error}"
        );
    }
}

#[test]
fn a_script_of_a_restricted_mode_cannot_start_the_repl() {
    for mode in PROMISE_MODES {
        assert_eq!(
            eval(
                &filter_state(mode),
                "return select(2, pcall(pandoc.cli.repl))"
            ),
            "pandoc.cli.repl needs the io library of full mode",
            "{mode:?}"
        );
    }
}

fn doc_with_text(text: &str) -> Pandoc {
    Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str(Text::from(text))])],
        ..Pandoc::default()
    }
}

fn first_str(doc: &Pandoc) -> String {
    match doc.blocks.first() {
        Some(Block::Para(inlines)) => match inlines.first() {
            Some(Inline::Str(text)) => text.to_string(),
            other => format!("{other:?}"),
        },
        other => format!("{other:?}"),
    }
}

#[test]
fn a_document_of_a_restricted_mode_never_sees_a_change_of_an_earlier_document() {
    let filter = LuaFilter {
        path: "two-documents.lua",
        source: br"
        local before = table.concat({
          tostring(LEAK),
          tostring(rawget(string, 'leak')),
          tostring(rawget(pandoc, 'leak')),
          tostring(rawget(pandoc.List, 'leak')),
          tostring(rawget(lpeg, 'leak')),
          tostring(COUNT and COUNT()),
        }, ' ')
        function Str(s)
          if s.text == 'write' then
            LEAK = 1
            for _, t in ipairs { string, pandoc, pandoc.List, lpeg } do pcall(rawset, t, 'leak', 1) end
            local hidden = { n = 0 }
            COUNT = function() hidden.n = hidden.n + 1 return hidden.n end
            COUNT()
          end
          return pandoc.Str(before)
        end",
    };
    let _guard = enable_thread_pool();
    reset_pool_stats();
    for mode in PROMISE_MODES {
        let mut environment = environment();
        environment.mode = mode;
        let mut context = Context::pure();
        let mut first = doc_with_text("write");
        apply_filter(&mut first, &filter, &environment, &mut context).unwrap();
        assert_eq!(first_str(&first), "nil nil nil nil nil nil", "{mode:?}");
        let mut second = doc_with_text("read");
        apply_filter(&mut second, &filter, &environment, &mut context).unwrap();
        assert_eq!(first_str(&second), "nil nil nil nil nil nil", "{mode:?}");
    }
    assert_eq!(pool_stats(), crate::PoolStats::default());
}

type StreamWrites = Arc<Mutex<Vec<(StandardStream, Vec<u8>)>>>;

struct StreamHost(StreamWrites);

impl Host for StreamHost {
    fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
        if let Ok(mut writes) = self.0.lock() {
            writes.push((stream, bytes.to_vec()));
        }
    }
}

#[test]
fn a_script_of_a_restricted_mode_writes_only_to_the_host() {
    let filter = LuaFilter {
        path: "streams.lua",
        source: br"
        function Pandoc(doc)
          print('a', 1, nil)
          if io then io.write('w') io.stderr:write('e') end
          warn('@on')
          warn('note')
          return doc
        end",
    };
    let has_warning = |context: &Context| {
        context.log().iter().any(
            |message| matches!(message, LogMessage::ScriptingWarning(text, _) if text == "note"),
        )
    };
    for mode in PROMISE_MODES {
        let mut environment = environment();
        environment.mode = mode;
        let writes = StreamWrites::default();
        let mut context = Context::new(Box::new(StreamHost(Arc::clone(&writes))));
        apply_filter(&mut Pandoc::default(), &filter, &environment, &mut context).unwrap();
        let mut expected = vec![(StandardStream::Output, b"a\t1\tnil\n".to_vec())];
        if mode == Mode::Sandboxed {
            expected.push((StandardStream::Output, b"w".to_vec()));
            expected.push((StandardStream::Error, b"e".to_vec()));
        }
        expected.push((StandardStream::Error, b"Lua warning: note\n".to_vec()));
        assert_eq!(*writes.lock().unwrap(), expected, "{mode:?}");
        assert!(has_warning(&context), "{mode:?}");

        let mut server = Context::pure();
        apply_filter(&mut Pandoc::default(), &filter, &environment, &mut server).unwrap();
        assert!(has_warning(&server), "{mode:?}");
    }
}
