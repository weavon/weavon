use weavon_ast::{Block, Inline, Pandoc, Text};
use weavon_core::{CompatMode, Context};

use super::TEST_LIMITS;
use crate::{
    FilterEnvironment, LuaFilter, Mode, RuntimeLimits, apply_filter, enable_thread_pool,
    pool_stats, reset_pool_stats,
};

fn doc_with_text(text: &str) -> Pandoc {
    Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str(Text::from(text))])],
        ..Pandoc::default()
    }
}

fn first_str(doc: &Pandoc) -> String {
    match doc.blocks.first() {
        Some(Block::Para(inlines)) => match inlines.first() {
            Some(Inline::Str(s)) => s.to_string(),
            other => format!("{other:?}"),
        },
        other => format!("{other:?}"),
    }
}

#[test]
fn vm_pool_reuses_states_and_respects_cache_key() {
    let _guard = enable_thread_pool();
    reset_pool_stats();

    let filter_a = LuaFilter {
        path: "upper.lua",
        source: b"local n = 0
function Str(el)
  n = n + 1
  return pandoc.Str(el.text:upper() .. ':' .. n)
end",
    };
    let filter_b = LuaFilter {
        path: "upper.lua",
        source: b"function Str(el) return pandoc.Str('B:' .. el.text) end",
    };

    let mut env = FilterEnvironment::new("html");
    env.limits = TEST_LIMITS;
    let mut ctx = Context::pure();

    let mut d1 = doc_with_text("one");
    apply_filter(&mut d1, &filter_a, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&d1), "ONE:1");
    let s1 = pool_stats();
    assert_eq!(s1.misses, 1);
    assert_eq!(s1.hits, 0);
    assert_eq!(s1.cached, 1);

    // Second doc with same key reuses the cached VM AND starts local `n` fresh at 0.
    let mut d2 = doc_with_text("two");
    apply_filter(&mut d2, &filter_a, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&d2), "TWO:1");
    let s2 = pool_stats();
    assert_eq!(s2.misses, 1);
    assert_eq!(s2.hits, 1);
    assert_eq!(s2.cached, 1);

    // Different content hash -> miss.
    let mut d3 = doc_with_text("three");
    apply_filter(&mut d3, &filter_b, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&d3), "B:three");
    assert_eq!(pool_stats().misses, 2);

    let mut env_restricted = env.clone();
    env_restricted.mode = Mode::Restricted;
    let mut d4 = doc_with_text("four");
    apply_filter(&mut d4, &filter_a, &env_restricted, &mut ctx).unwrap();
    assert_eq!(first_str(&d4), "FOUR:1");
    assert_eq!(pool_stats().misses, 2);

    // Different compat_mode -> miss.
    let mut ctx_native = Context::pure();
    ctx_native.set_compat_mode(CompatMode::Native);
    let mut d5 = doc_with_text("five");
    apply_filter(&mut d5, &filter_a, &env, &mut ctx_native).unwrap();
    assert_eq!(first_str(&d5), "FIVE:1");
    assert_eq!(pool_stats().misses, 3);

    // Different limits -> miss.
    let mut env_lim = env.clone();
    env_lim.limits = RuntimeLimits {
        max_instructions: Some(1_000_000),
        max_memory: TEST_LIMITS.max_memory,
    };
    let mut d6 = doc_with_text("six");
    apply_filter(&mut d6, &filter_a, &env_lim, &mut ctx).unwrap();
    assert_eq!(first_str(&d6), "SIX:1");
    assert_eq!(pool_stats().misses, 4);

    drop(_guard);
    assert_eq!(pool_stats().cached, 0);
}

#[test]
fn vm_pool_isolates_globals_metatables_registry_modules_and_open_files() {
    let _guard = enable_thread_pool();
    reset_pool_stats();

    let dir =
        std::env::temp_dir().join(format!("weavon-lua-pool-isolation-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let file_path = dir.join("doc1_open.txt");
    let file_path_str = file_path.to_string_lossy().replace('\\', "/");

    let script = format!(
        r#"
function Pandoc(doc)
  local tag = pandoc.utils.stringify(doc)
  if tag == 'doc1' then
    -- 1. Global mutation and deletion
    LEAKED_GLOBAL = 'from-doc1'
    _G.extra_table = {{ secret = 1 }}
    getmetatable('').leaked_str_mt = 'from-doc1'
    pandoc.List.leaked_list_method = 'from-doc1'
    -- 4. Loaded module
    package.loaded['leaked.mod'] = {{ origin = 'doc1' }}
    -- 5. Open file left unclosed + redirected default io.output
    local f = assert(io.open({file_path_str:?}, 'w'))
    f:write('written-by-doc1')
    io.output(f)
    -- 6. Mutate PANDOC_WRITER_OPTIONS and verify doc1's PANDOC_READER_OPTIONS
    assert(PANDOC_READER_OPTIONS.columns == 55, 'doc1 reader columns: ' .. tostring(PANDOC_READER_OPTIONS.columns))
    PANDOC_WRITER_OPTIONS.columns = 22
    return pandoc.Pandoc({{pandoc.Para({{pandoc.Str('doc1-ok|' .. FORMAT .. '|' .. PANDOC_STATE.input_files[1])}})}})
  else
    assert(LEAKED_GLOBAL == nil, 'global leaked: ' .. tostring(LEAKED_GLOBAL))
    assert(_G.extra_table == nil, 'extra_table leaked')
    assert(getmetatable('').leaked_str_mt == nil, 'string metatable leaked')
    assert(pandoc.List.leaked_list_method == nil, 'pandoc.List metatable leaked')
    assert(debug.getmetatable(pandoc.Str('x')).leaked_ast_mt == nil, 'AST metatable leaked')
    assert(debug.getregistry().leaked_reg == nil, 'registry leaked')
    assert(package.loaded['leaked.mod'] == nil, 'package.loaded leaked')
    assert(io.output() == io.stdout, 'io.output redirected file leaked')
    assert(PANDOC_READER_OPTIONS.columns == 99, 'reader options leaked: ' .. tostring(PANDOC_READER_OPTIONS.columns))
    assert(PANDOC_WRITER_OPTIONS.columns == 80, 'writer options leaked: ' .. tostring(PANDOC_WRITER_OPTIONS.columns))
    return pandoc.Pandoc({{pandoc.Para({{pandoc.Str('doc2-clean|' .. FORMAT .. '|' .. PANDOC_STATE.input_files[1])}})}})
  end
end
"#
    );

    let filter = LuaFilter {
        path: "isolate.lua",
        source: script.as_bytes(),
    };

    let mut env1 = FilterEnvironment::new("html");
    env1.limits = TEST_LIMITS;
    env1.reader_options.columns = 55;
    env1.input_files = vec![Text::from("first.md")];

    let mut env2 = FilterEnvironment::new("latex");
    env2.limits = TEST_LIMITS;
    env2.reader_options.columns = 99;
    env2.writer_options.columns = 80;
    env2.input_files = vec![Text::from("second.md")];

    let mut ctx = Context::pure();
    let mut d1 = doc_with_text("doc1");
    apply_filter(&mut d1, &filter, &env1, &mut ctx).unwrap();
    assert_eq!(first_str(&d1), "doc1-ok|html|first.md");

    // The unclosed file handle from doc1 was closed and flushed before doc2 ran.
    let written = std::fs::read_to_string(&file_path).unwrap_or_default();
    assert_eq!(written, "written-by-doc1");

    let mut d2 = doc_with_text("doc2");
    apply_filter(&mut d2, &filter, &env2, &mut ctx).unwrap();
    assert_eq!(first_str(&d2), "doc2-clean|latex|second.md");

    // Pool reused the same VM (hits == 1) after full reset!
    assert_eq!(pool_stats().hits, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vm_pool_resets_instruction_budget_and_evicts_stopped_or_tainted_states() {
    let _guard = enable_thread_pool();
    reset_pool_stats();

    // Budget big enough for one doc (~40k instructions) but NOT two cumulative docs if un-reset.
    let filter = LuaFilter {
        path: "loop.lua",
        source: b"function Str(el)
  local s = 0
  if el.text == 'boom' then
    while true do s = s + 1 end
  end
  for i = 1, 8000 do s = s + i end
  return pandoc.Str(el.text .. ':' .. s)
end",
    };

    let mut env = FilterEnvironment::new("html");
    env.limits = RuntimeLimits {
        max_instructions: Some(120_000),
        max_memory: Some(16 << 20),
    };
    let mut ctx = Context::pure();

    // Run 4 docs in a row; if instruction counter were not reset, doc 3 or 4 would fail.
    for idx in 0..4 {
        let mut d = doc_with_text(&format!("ok{idx}"));
        apply_filter(&mut d, &filter, &env, &mut ctx).unwrap();
        assert_eq!(first_str(&d), format!("ok{idx}:32004000"));
    }
    assert_eq!(pool_stats().hits, 3);
    assert_eq!(pool_stats().evictions, 0);

    // Hit the instruction limit -> must fail AND evict the stopped state.
    let mut bad = doc_with_text("boom");
    let err = apply_filter(&mut bad, &filter, &env, &mut ctx).unwrap_err();
    assert!(
        err.to_string().contains("instruction limit"),
        "unexpected error: {err}"
    );
    assert_eq!(pool_stats().evictions, 1);
    assert_eq!(pool_stats().cached, 0);

    // Next doc gets a fresh healthy state and succeeds.
    let mut after = doc_with_text("recovered");
    apply_filter(&mut after, &filter, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&after), "recovered:32004000");

    // A filter that installs a custom debug hook taints and evicts its state.
    let hook_filter = LuaFilter {
        path: "hook.lua",
        source: b"function Str(el)
  if el.text == 'hook' then
    debug.sethook(function() end, 'c')
  end
  return pandoc.Str('H:' .. el.text)
end",
    };
    let mut h1 = doc_with_text("hook");
    apply_filter(&mut h1, &hook_filter, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&h1), "H:hook");
    assert_eq!(pool_stats().evictions, 2);

    let mut h2 = doc_with_text("clean");
    apply_filter(&mut h2, &hook_filter, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&h2), "H:clean");
}

#[test]
fn vm_pool_runs_independently_across_parallel_worker_threads() {
    let filter_src = b"function Str(el) return pandoc.Str(el.text:upper()) end";
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for worker_id in 0..4usize {
            handles.push(scope.spawn(move || {
                let _guard = enable_thread_pool();
                reset_pool_stats();
                let filter = LuaFilter {
                    path: "parallel.lua",
                    source: filter_src,
                };
                let mut env = FilterEnvironment::new("html");
                env.limits = TEST_LIMITS;
                let mut ctx = Context::pure();
                for doc_id in 0..10usize {
                    let mut doc = doc_with_text(&format!("w{worker_id}_d{doc_id}"));
                    apply_filter(&mut doc, &filter, &env, &mut ctx).unwrap();
                    assert_eq!(first_str(&doc), format!("W{worker_id}_D{doc_id}"));
                }
                let stats = pool_stats();
                assert_eq!(stats.misses, 1);
                assert_eq!(stats.hits, 9);
                assert_eq!(stats.evictions, 0);
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

fn run_two_documents(source: &[u8], limits: RuntimeLimits) -> (String, String) {
    let filter = LuaFilter {
        path: "two-documents.lua",
        source,
    };
    let mut env = FilterEnvironment::new("html");
    env.limits = limits;
    let mut ctx = Context::pure();
    let mut first = doc_with_text("write");
    apply_filter(&mut first, &filter, &env, &mut ctx).unwrap();
    let mut second = doc_with_text("read");
    apply_filter(&mut second, &filter, &env, &mut ctx).unwrap();
    (first_str(&first), first_str(&second))
}

/// Each document gives `nil true nil nil 0 1 true 200`, as
/// `GHCRTS=-M3g $WEAVON_ORACLE_PANDOC FILE -t plain --lua-filter` gives in
/// one run for each of 2 files.
#[test]
fn a_reused_state_shows_no_change_of_an_earlier_document() {
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let (first, second) = run_two_documents(
        br"
        local n = 0
        local count = (function()
          local hidden = { n = 0 }
          return function() hidden.n = hidden.n + 1 return hidden.n end
        end)()
        local function probes()
          local deep = lpeg.P{ 'S'; S = 'a' * lpeg.V'S' + 'b' }
          local matched = pcall(lpeg.match, deep, string.rep('a', 50) .. 'b')
          local fresh = math.random(1 << 30)
          math.randomseed(7)
          local seeded = math.random(1 << 30)
          return table.concat({
            tostring(rawget(getmetatable(lpeg.P(0)), 'leak')),
            tostring(matched),
            tostring(rawget(getmetatable(''), 'leak')),
            tostring(rawget(pandoc.List, 'leak')),
            tostring(n),
            tostring(count()),
            tostring(fresh ~= seeded),
            tostring(collectgarbage('setpause', 200)),
          }, ' ')
        end
        function Pandoc(doc)
          local seen = probes()
          n = n + 1
          if pandoc.utils.stringify(doc) == 'write' then
            getmetatable(lpeg.P(0)).leak = 1
            lpeg.setmaxstack(10)
            getmetatable('').leak = 1
            pandoc.List.leak = 1
            math.randomseed(7)
            collectgarbage('setpause', 1000)
          end
          return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(seen) }) })
        end",
        TEST_LIMITS,
    );
    assert_eq!(first, "nil true nil nil 0 1 true 200");
    assert_eq!(second, "nil true nil nil 0 1 true 200");
    assert_eq!(pool_stats().hits, 1);
    assert_eq!(pool_stats().evictions, 0);
}

const HIDDEN_TABLE: &str = r"
local function hidden_table()
  local reachable = {}
  local function mark(t)
    if type(t) ~= 'table' or reachable[t] then return end
    reachable[t] = true
    for k, v in next, t do mark(k) mark(v) end
    mark(debug.getmetatable(t))
  end
  mark(_G)
  mark(debug.getmetatable(''))
  local seen = {}
  local function scan(t, depth)
    local keys = {}
    for k in next, t do if type(k) == 'string' then keys[#keys + 1] = k end end
    table.sort(keys)
    for _, k in ipairs(keys) do
      local v = rawget(t, k)
      if type(v) == 'function' and not seen[v] then
        seen[v] = true
        if debug.getinfo(v, 'S').what == 'Lua' then
          for i = 1, 255 do
            local name, up = debug.getupvalue(v, i)
            if name == nil then break end
            if type(up) == 'table' and not reachable[up] then return up end
          end
        end
      elseif type(v) == 'table' and depth < 4 and not seen[v] then
        seen[v] = true
        local found = scan(v, depth + 1)
        if found then return found end
      end
    end
  end
  return scan(pandoc, 0)
end
";

/// Each document gives `fresh`, as the oracle gives in one run for each of
/// 2 files.
#[test]
fn a_change_that_only_an_upvalue_reaches_never_reaches_the_next_document() {
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let source = format!(
        "{HIDDEN_TABLE}
        function Pandoc(doc)
          local t = hidden_table()
          assert(t, 'no hidden table')
          local seen = rawget(t, 'leak') == nil and 'fresh' or 'changed'
          rawset(t, 'leak', 1)
          return pandoc.Pandoc({{ pandoc.Para({{ pandoc.Str(seen) }}) }})
        end"
    );
    let (first, second) = run_two_documents(source.as_bytes(), TEST_LIMITS);
    assert_eq!((first.as_str(), second.as_str()), ("fresh", "fresh"));
    assert_eq!(pool_stats().evictions, 2);
}

#[test]
fn a_document_that_sets_a_hook_leaves_the_limits_for_the_next_document() {
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let filter = LuaFilter {
        path: "hook-then-loop.lua",
        source: br"
        local up = 0
        local function f() return up end
        function Pandoc(doc)
          local light = debug.upvalueid(f, 1)
          if pandoc.utils.stringify(doc) == 'write' then
            local sethook = debug.sethook
            for i = 1, 10 do
              local name, value = debug.getupvalue(debug.sethook, i)
              if name == nil then break end
              if type(value) == 'function' then sethook = value end
            end
            sethook(function() end, 'c')
            debug.setmetatable(light, { leaked = true })
            return doc
          end
          assert(debug.getmetatable(light) == nil, 'the metatable of light userdata leaked')
          local s = 0
          for i = 1, 200000 do s = s + i end
          return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(tostring(s)) }) })
        end",
    };
    let mut env = FilterEnvironment::new("html");
    env.limits = RuntimeLimits {
        max_instructions: Some(50_000),
        max_memory: TEST_LIMITS.max_memory,
    };
    let mut ctx = Context::pure();
    let mut first = doc_with_text("write");
    apply_filter(&mut first, &filter, &env, &mut ctx).unwrap();
    let mut second = doc_with_text("read");
    let error = apply_filter(&mut second, &filter, &env, &mut ctx).unwrap_err();
    assert!(
        error.to_string().contains(crate::INSTRUCTION_LIMIT_MESSAGE),
        "{error}"
    );
}

const SCOPED_FUNCTIONS: &[u8] = br"
local function names(t)
  local out = {}
  for k, v in pairs(t) do out[#out + 1] = tostring(k) .. ':' .. type(v) end
  table.sort(out)
  return table.concat(out, ',')
end
local function result(ok, value)
  return tostring(ok) .. ':' .. (ok and type(value) or tostring(value))
end
function Pandoc(doc)
  local listing = pandoc.system.list_directory('.')
  local _, pipe_failure = pcall(pandoc.pipe, 'false', {}, '')
  warn('seen')
  local seen = table.concat({
    type(warn), names(pandoc.system), type(pandoc.utils.citeproc),
    type(pandoc.template.compile), type(pandoc.readers), type(pandoc.writers),
    result(pcall(pandoc.read, 'text', 'markdown')),
    result(pcall(pandoc.write, doc, 'html')),
    result(pcall(pandoc.template.compile, '$x$')),
    result(pcall(pandoc.path.exists, '.')),
    result(pcall(pandoc.system.get_working_directory)),
    type(pipe_failure), tostring(#PANDOC_STATE.log),
    tostring(rawget(getmetatable(listing), 'leak')),
    tostring(type(pipe_failure) == 'table' and rawget(getmetatable(pipe_failure), 'leak')),
  }, ' ')
  if pandoc.utils.stringify(doc) == 'write' then
    getmetatable(listing).leak = 1
    if type(pipe_failure) == 'table' then getmetatable(pipe_failure).leak = 1 end
  end
  return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(seen) }) })
end";

#[test]
fn a_reused_state_has_each_function_of_the_run() {
    let filter = LuaFilter {
        path: "scoped.lua",
        source: SCOPED_FUNCTIONS,
    };
    let mut env = FilterEnvironment::new("html");
    env.limits = TEST_LIMITS;
    let run = |text: &str| {
        let mut doc = doc_with_text(text);
        apply_filter(&mut doc, &filter, &env, &mut Context::pure()).unwrap();
        first_str(&doc)
    };
    let fresh = run("read");

    let _guard = enable_thread_pool();
    reset_pool_stats();
    assert_eq!(run("write"), fresh);
    assert_eq!(run("read"), fresh);
    assert_eq!(pool_stats().hits, 1);
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_turns_the_lua_warnings_on_in_one_document() {
    if !super::host::in_child() {
        return;
    }
    let _guard = enable_thread_pool();
    let source = br"
    function Pandoc(doc)
      local text = pandoc.utils.stringify(doc)
      if text == 'write' then warn('@on') end
      warn('warning of ' .. text)
      return doc
    end";
    run_two_documents(source, TEST_LIMITS);
    assert_eq!(pool_stats().hits, 1);
}

#[cfg(unix)]
#[test]
fn a_reused_state_starts_with_the_lua_warnings_off() {
    let output = super::host::run_child_test(
        "tests::pool::child_turns_the_lua_warnings_on_in_one_document",
        &[],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Lua warning: warning of write"), "{stderr}");
    assert!(!stderr.contains("Lua warning: warning of read"), "{stderr}");
}

#[test]
fn init_lua_runs_again_for_each_document_on_a_reused_state() {
    let filter = LuaFilter {
        path: "init_seen.lua",
        source: br"
        function Pandoc(doc)
          local seen = table.concat({
            tostring(INIT_RUNS), tostring(pandoc.utils.init_runs),
            tostring(('').init_runs), tostring(FILTER_RAN),
          }, ' ')
          FILTER_RAN = true
          return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(seen) }) })
        end",
    };
    let mut env = FilterEnvironment::new("html");
    env.limits = TEST_LIMITS;
    env.init = Some(std::sync::Arc::from(
        &br"
        INIT_RUNS = (INIT_RUNS or 0) + 1
        pandoc.utils.init_runs = (pandoc.utils.init_runs or 0) + 1
        string.init_runs = (string.init_runs or 0) + 1"[..],
    ));
    let _guard = enable_thread_pool();
    reset_pool_stats();
    for text in ["one", "two"] {
        let mut doc = doc_with_text(text);
        apply_filter(&mut doc, &filter, &env, &mut Context::pure()).unwrap();
        assert_eq!(first_str(&doc), "1 1 1 nil", "{text}");
    }
    let stats = pool_stats();
    assert_eq!((stats.hits, stats.evictions), (1, 0));
}

#[test]
fn a_state_whose_init_lua_fails_leaves_the_pool() {
    let filter = LuaFilter {
        path: "init_fails.lua",
        source: br"
        function Pandoc(doc)
          return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(tostring(HALF_DONE)) }) })
        end",
    };
    let mut failing = FilterEnvironment::new("html");
    failing.limits = TEST_LIMITS;
    failing.init = Some(std::sync::Arc::from(
        &b"HALF_DONE = true error('stop here')"[..],
    ));
    let mut plain = failing.clone();
    plain.init = None;
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let error = apply_filter(
        &mut doc_with_text("one"),
        &filter,
        &failing,
        &mut Context::pure(),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("Couldn't load 'init.lua'"),
        "{error}"
    );
    assert!(error.to_string().contains("stop here"), "{error}");
    let mut doc = doc_with_text("two");
    apply_filter(&mut doc, &filter, &plain, &mut Context::pure()).unwrap();
    assert_eq!(first_str(&doc), "nil");
    let stats = pool_stats();
    assert_eq!((stats.hits, stats.misses, stats.evictions), (0, 2, 1));
}

#[test]
fn a_pooled_state_forgets_the_options_of_the_last_scaffolding_writer() {
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let filter = LuaFilter {
        path: "scaffolding.lua",
        source: b"function Pandoc(doc)
  local writer, seen = pandoc.scaffolding.Writer, nil
  writer.Inline.Str = function(str, opts)
    seen = opts and opts.columns or 'none'
    return str.text
  end
  writer.Block.Para = function(para) return writer.Inlines(para.content) end
  writer.Inline(pandoc.Str 'x')
  local first = tostring(seen)
  writer(doc, pandoc.WriterOptions {columns = 7})
  return pandoc.Pandoc {pandoc.Para {pandoc.Str(first .. seen)}}
end",
    };
    let mut environment = FilterEnvironment::new("html");
    environment.limits = TEST_LIMITS;
    for hits in 0..2 {
        let mut doc = doc_with_text("a");
        apply_filter(&mut doc, &filter, &environment, &mut Context::pure()).unwrap();
        assert_eq!(first_str(&doc), "none7");
        assert_eq!(pool_stats().hits, hits);
    }
}

#[test]
fn pooled_state_isolates_orphaned_and_global_gc_finalizers() {
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let filter = LuaFilter {
        path: "gc_leak.lua",
        source: br"
function Pandoc(doc)
  local secret = pandoc.utils.stringify(doc)
  local seen = tostring(LEAKED) .. '|' .. tostring(LEAKED_GLOBAL)
  setmetatable({}, { __gc = function() LEAKED = secret end })
  HOLDER = setmetatable({}, { __gc = function() LEAKED_GLOBAL = secret end })
  return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(secret .. ' sees ' .. seen) }) })
end",
    };
    let mut env = FilterEnvironment::new("html");
    env.limits = TEST_LIMITS;
    let mut ctx = Context::pure();
    for i in 1..=4 {
        let mut doc = doc_with_text(&format!("Secret {i}"));
        apply_filter(&mut doc, &filter, &env, &mut ctx).unwrap();
        assert_eq!(first_str(&doc), format!("Secret {i} sees nil|nil"));
    }
    assert_eq!(pool_stats().hits, 3);
    assert_eq!(pool_stats().evictions, 0);
}

#[test]
fn pooled_state_isolates_chained_and_self_rearming_gc_finalizers() {
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let chained = LuaFilter {
        path: "gc_chain.lua",
        source: br"
function Pandoc(doc)
  local secret = pandoc.utils.stringify(doc)
  local seen = tostring(LEAKED)
  setmetatable({}, {
    __gc = function()
      setmetatable({}, {
        __gc = function()
          LEAKED = secret
        end,
      })
    end,
  })
  return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(seen) }) })
end",
    };
    let mut env = FilterEnvironment::new("html");
    env.limits = TEST_LIMITS;
    let mut ctx = Context::pure();
    for text in ["doc1", "doc2"] {
        let mut doc = doc_with_text(text);
        apply_filter(&mut doc, &chained, &env, &mut ctx).unwrap();
        assert_eq!(first_str(&doc), "nil");
    }

    reset_pool_stats();
    let rearming = LuaFilter {
        path: "gc_rearm.lua",
        source: br"
local function arm(secret)
  setmetatable({}, {
    __gc = function()
      LEAKED = secret
      arm(secret)
    end,
  })
end
function Pandoc(doc)
  local secret = pandoc.utils.stringify(doc)
  local seen = tostring(LEAKED)
  arm(secret)
  return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(seen) }) })
end",
    };
    for text in ["doc1", "doc2"] {
        let mut doc = doc_with_text(text);
        apply_filter(&mut doc, &rearming, &env, &mut ctx).unwrap();
        assert_eq!(first_str(&doc), "nil");
    }
    assert!(pool_stats().evictions >= 2);
}

#[test]
fn pooled_state_evicts_runaway_finalizer_under_instruction_limit() {
    let _guard = enable_thread_pool();
    reset_pool_stats();
    let filter = LuaFilter {
        path: "gc_loop.lua",
        source: br"
function Pandoc(doc)
  local seen = tostring(LEAKED)
  if pandoc.utils.stringify(doc) == 'bomb' then
    setmetatable({}, {
      __gc = function()
        LEAKED = 'ran'
        while true do end
      end,
    })
  end
  return pandoc.Pandoc({ pandoc.Para({ pandoc.Str(seen) }) })
end",
    };
    let mut env = FilterEnvironment::new("html");
    env.limits = RuntimeLimits {
        max_instructions: Some(50_000),
        max_memory: TEST_LIMITS.max_memory,
    };
    let mut ctx = Context::pure();
    let mut d1 = doc_with_text("bomb");
    apply_filter(&mut d1, &filter, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&d1), "nil");
    assert_eq!(pool_stats().evictions, 1);

    let mut d2 = doc_with_text("clean");
    apply_filter(&mut d2, &filter, &env, &mut ctx).unwrap();
    assert_eq!(first_str(&d2), "nil");
}

#[test]
fn has_table_finalizers_reads_registry_without_metamethods_or_allocation() {
    let runtime = crate::LuaRuntime::with_limits(Mode::Full, TEST_LIMITS).unwrap();
    let lua = runtime.lua();
    assert!(!crate::bridge::has_table_finalizers(lua));

    let debug = crate::bridge::debug_library(lua).unwrap();
    lua.globals().set("debug", debug).unwrap();
    lua.load(
        r"
        _G.victim = setmetatable({}, { __gc = function() end })
        local reg = debug.getregistry()
        reg._CLIBS = nil
        collectgarbage()
        debug.setmetatable(reg, {
          __index = function(_, k)
            _G.reg_index_called = k
            return _G.victim
          end,
        })
        ",
    )
    .exec()
    .unwrap();

    assert!(crate::bridge::has_table_finalizers(lua));
    let called: mlua::Value = lua.globals().get("reg_index_called").unwrap();
    assert!(
        called.is_nil(),
        "has_table_finalizers invoked registry __index for {called:?}"
    );

    let bare = mlua::Lua::new();
    let _ = bare.set_memory_limit(bare.used_memory().max(1));
    assert!(!crate::bridge::has_table_finalizers(&bare));
}
