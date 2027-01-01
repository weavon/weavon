use std::time::{Duration, Instant};

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, Error};

use super::{environment, eval, state, unlimited};
use crate::{INSTRUCTION_LIMIT_MESSAGE, LuaFilter, LuaRuntime, Mode, RuntimeLimits, apply_filter};

fn filter_output(source: &str) -> String {
    let mut doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("a".into())])],
        ..Pandoc::default()
    };
    let filter = LuaFilter {
        path: "debug.lua",
        source: source.as_bytes(),
    };
    apply_filter(&mut doc, &filter, &environment(), &mut Context::pure()).unwrap();
    match doc.blocks.first() {
        Some(Block::Para(inlines)) => match inlines.first() {
            Some(Inline::Str(text)) => text.to_string(),
            other => format!("{other:?}"),
        },
        other => format!("{other:?}"),
    }
}

fn filter_value(code: &str) -> String {
    filter_output(&format!(
        "local result = (function()\n{code}\nend)()\n\
         function Pandoc() return pandoc.Pandoc({{pandoc.Para({{pandoc.Str(result)}})}}) end"
    ))
}

fn run_until_the_deadline(source: &str) -> Error {
    let filter_source = say!("function Pandoc(doc)\n{}\nend", source);
    let filter = LuaFilter {
        path: "endless-hook.lua",
        source: filter_source.as_bytes(),
    };
    let mut context = Context::pure();
    context.set_deadline(Some(Instant::now() + Duration::from_millis(100)));
    let start = Instant::now();
    let error = apply_filter(
        &mut Pandoc::default(),
        &filter,
        &unlimited(Mode::Full),
        &mut context,
    )
    .unwrap_err();
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < Duration::from_secs(10), "{source}");
    }
    error
}

/// The expected text is the output of `GHCRTS=-M3g $WEAVON_ORACLE_PANDOC lua`
/// on the same script.
#[test]
fn the_debug_library_gives_the_results_of_pandoc_on_values_of_the_host() {
    let results = filter_value(
        r#"
        local lines = {}
        local function show(value)
          local kind = type(value)
          if kind == 'table' or kind == 'function' or kind == 'userdata' or kind == 'thread' then
            return kind
          end
          return tostring(value)
        end
        local function add(label, ...)
          local t = table.pack(...)
          for i = 1, t.n do t[i] = show(t[i]) end
          lines[#lines + 1] = label .. ': ' .. table.concat(t, ' ', 1, t.n)
        end
        add('getupvalue of a C function', pcall(debug.getupvalue, math.random, 1))
        add('getupvalue past the last', pcall(debug.getupvalue, math.random, 2))
        add('upvalueid of a C function', pcall(debug.upvalueid, math.random, 1))
        add('upvalueid past the last', pcall(debug.upvalueid, math.random, 2))
        add('setupvalue past the last', pcall(debug.setupvalue, math.random, 2, 0))
        local registry = debug.getregistry()
        add('registry', registry[2] == _G, registry._LOADED.string == string)
        add('getmetatable of a file', debug.getmetatable(io.stdout) == getmetatable(io.stdout))
        local file = io.tmpfile()
        local mt = debug.getmetatable(file)
        add('setmetatable of a file', debug.setmetatable(file, nil) == file, getmetatable(file))
        debug.setmetatable(file, mt)
        file:close()
        add('setuservalue of a file', debug.setuservalue(io.stdout, {}, 1))
        add('getuservalue of a file', debug.getuservalue(io.stdout, 1))
        table.sort({ 2, 1 }, function(a, b)
          local name, value = debug.getlocal(2, 1)
          add('setlocal of a C level', name, debug.setlocal(2, 1, value))
          return a < b
        end)
        return table.concat(lines, '\n')
        "#,
    );
    assert_eq!(
        results,
        "getupvalue of a C function: true  userdata\n\
         getupvalue past the last: true\n\
         upvalueid of a C function: true userdata\n\
         upvalueid past the last: true nil\n\
         setupvalue past the last: true\n\
         registry: true true\n\
         getmetatable of a file: true\n\
         setmetatable of a file: true nil\n\
         setuservalue of a file: nil\n\
         getuservalue of a file: nil\n\
         setlocal of a C level: (C temporary) (C temporary)"
    );
}

/// The oracle stops the process on this call. Row I-LUA-36 in
/// `docs/ISSUES.md` records the difference.
#[test]
fn a_change_to_an_upvalue_of_a_c_function_gives_an_error() {
    let result = filter_value(
        "local ok, message = pcall(debug.setupvalue, math.random, 1, 0) \
         return tostring(ok) .. ' ' .. tostring(message):match('%((.*)%)$') \
         .. ' ' .. math.type(math.random(3))",
    );
    assert_eq!(result, "false Lua function expected integer");
}

/// The expected texts are those of the oracle.
#[test]
fn setupvalue_checks_its_arguments_in_the_order_of_lua() {
    let result = filter_value(
        "local lines = {} \
         for _, args in ipairs { { math.random, 1 }, { math.random }, { math.random, 'x', 1 }, \
           { 1, 1, 1 } } do \
           lines[#lines + 1] = select(2, pcall(debug.setupvalue, table.unpack(args))) \
         end \
         return table.concat(lines, '|')",
    );
    assert_eq!(
        result,
        "bad argument #3 to 'debug.setupvalue' (value expected)|\
         bad argument #3 to 'debug.setupvalue' (value expected)|\
         bad argument #2 to 'debug.setupvalue' (number expected, got string)|\
         bad argument #1 to 'debug.setupvalue' (function expected, got number)"
    );
}

#[test]
fn a_script_keeps_each_use_of_the_debug_library_on_its_own_values() {
    let uses = filter_value(
        r#"
        local lines = {}
        local function add(...)
          local t = table.pack(...)
          for i = 1, t.n do t[i] = tostring(t[i]) end
          lines[#lines + 1] = table.concat(t, ' ')
        end
        local up = 1
        local function f() return up end
        local function g() return 0 end
        local other = 7
        local function h() return other end
        add('getupvalue', debug.getupvalue(f, 1))
        add('setupvalue', debug.setupvalue(f, 1, 2), f())
        add('upvalueid', debug.upvalueid(f, 1) == debug.upvalueid(f, 1))
        debug.upvaluejoin(h, 1, f, 1)
        add('upvaluejoin', h())
        add('getinfo', debug.getinfo(1, 'S').what, debug.getinfo(print).what)
        local function locals(a)
          local name, value = debug.getlocal(1, 1)
          debug.setlocal(1, 1, 'changed')
          return name, value, a
        end
        add('getlocal and setlocal', locals('given'))
        local t = debug.setmetatable({}, { __index = function() return 'from mt' end })
        add('setmetatable of a table', t.x, debug.getmetatable(t) ~= nil)
        debug.setmetatable(0, { __index = { double = function(n) return n * 2 end } })
        add('setmetatable of a number', (3):double())
        debug.setmetatable(0, nil)
        add('getmetatable of a string', debug.getmetatable('').__index == string)
        add('getuservalue', select('#', debug.getuservalue(pandoc.Str 'a')))
        add('traceback', debug.traceback('x'):match('^x\nstack traceback:') ~= nil)
        add('gethook', debug.gethook())
        return table.concat(lines, '\n')
        "#,
    );
    assert_eq!(
        uses,
        "getupvalue up 1\n\
         setupvalue up 2\n\
         upvalueid true\n\
         upvaluejoin 2\n\
         getinfo Lua C\n\
         getlocal and setlocal a given changed\n\
         setmetatable of a table from mt true\n\
         setmetatable of a number 6\n\
         getmetatable of a string true\n\
         getuservalue 2\n\
         traceback true\n\
         gethook nil"
    );
}

#[test]
fn a_script_hook_gets_each_event_that_it_asks_for() {
    let runtime = state(Mode::Full);
    let events = eval(
        &runtime,
        r#"
        local events = { call = 0, ['return'] = 0, line = 0 }
        local function hook(event) events[event] = (events[event] or 0) + 1 end
        local function f() return 1 end
        debug.sethook(hook, 'crl')
        f()
        local got, mask, count = debug.gethook()
        debug.sethook()
        local after = debug.gethook()
        local counted = 0
        debug.sethook(function(event) if event == 'count' then counted = counted + 1 end end, '', 100)
        for i = 1, 100000 do end
        debug.sethook()
        local lines = 0
        local co = coroutine.create(function() local s = 0 for i = 1, 3 do s = s + i end return s end)
        debug.sethook(co, function(event) if event == 'line' then lines = lines + 1 end end, 'l')
        local main = debug.gethook()
        coroutine.resume(co)
        return table.concat({
          tostring(events.call > 0), tostring(events['return'] > 0), tostring(events.line > 0),
          tostring(got == hook), mask, count, tostring(after),
          tostring(counted >= 900 and counted <= 1100), tostring(lines > 0), tostring(main),
        }, ' ')
        "#,
    );
    assert_eq!(events, "true true true true crl 0 nil true true nil");
}

/// The expected counts are those of the oracle.
#[test]
fn a_hook_that_sets_a_new_hook_ends_the_count_events_of_the_old_one() {
    let runtime = state(Mode::Full);
    let counts = eval(
        &runtime,
        r#"
        local counts, switched = 0, false
        debug.sethook(function()
          if not switched then
            switched = true
            debug.sethook(function(event) if event == 'count' then counts = counts + 1 end end, 'c')
          end
        end, '', 1)
        for i = 1, 1500 do end
        debug.sethook()
        local old, new = 0, 0
        debug.sethook(function()
          old = old + 1
          if old == 1 then debug.sethook(function() new = new + 1 end, '', 1000000) end
        end, '', 1)
        for i = 1, 1500 do end
        debug.sethook()
        return counts .. ' ' .. old .. ' ' .. new
        "#,
    );
    assert_eq!(counts, "0 1 0");
}

#[test]
fn a_script_hook_does_not_remove_the_deadline() {
    for source in [
        "debug.sethook() while true do end",
        "debug.sethook(function() end, 'l') while true do end",
        "debug.sethook(function() end, '', 1) while true do end",
        "debug.sethook(function() while true do end end, 'l') local x = 1",
        "debug.sethook(function() while true do end end, '', 1) while true do end",
        "debug.sethook(function() pcall(function() while true do end end) end, 'l') local x = 1",
        "while true do debug.sethook(function() end, 'r') end",
        "while true do debug.sethook(function() end, 'l') debug.sethook() end",
        "coroutine.wrap(function() debug.sethook(function() end, 'l') while true do end end)()",
        "local co = coroutine.create(function() while true do end end) \
         debug.sethook(co, function() end, 'c') coroutine.resume(co) while true do end",
    ] {
        let error = run_until_the_deadline(source);
        assert_eq!(error.to_string(), crate::DEADLINE_MESSAGE, "{source}");
    }
}

fn assert_reaches_the_step_limit(source: &str) {
    let filter_source = say!("function Pandoc(doc)\n{}\nend", source);
    let filter = LuaFilter {
        path: "endless-hook.lua",
        source: filter_source.as_bytes(),
    };
    let mut context = Context::pure();
    context.limits.max_filter_steps = 50_000;
    let error = apply_filter(
        &mut Pandoc::default(),
        &filter,
        &unlimited(Mode::Full),
        &mut context,
    )
    .unwrap_err();
    assert_eq!(error.exit_code(), 83, "{source}: {error}");
    assert!(
        error.to_string().contains(INSTRUCTION_LIMIT_MESSAGE),
        "{source}: {error}"
    );
}

#[test]
fn a_script_hook_does_not_remove_the_step_limit() {
    for source in [
        "debug.sethook() while true do end",
        "debug.sethook(function() end, 'l') while true do end",
    ] {
        assert_reaches_the_step_limit(source);
    }
}

/// Deletes each entry of the registry that has no name, or puts the hook
/// record of a script there. Each `work` has an end, because a state without
/// limits does not stop.
#[test]
fn a_change_of_the_registry_does_not_remove_the_deadline_or_the_step_limit() {
    let delete = "for key in pairs(registry) do
            if type(key) == 'userdata' then registry[key] = nil end
        end";
    let replace = "local other = coroutine.create(function() end)
        local records = {}
        for key, value in pairs(registry) do
            if type(key) == 'userdata' and type(value) == 'userdata' then records[key] = value end
        end
        for key in pairs(records) do registry[key] = nil end
        debug.sethook(other, function() end, 'l')
        for key, value in pairs(registry) do
            local record = type(value) == 'table' and rawget(value, other)
            if record then for key in pairs(records) do registry[key] = record end end
        end";
    let instructions = "debug.sethook(function() end, 'l') for i = 1, 1000000 do end";
    let one_c_call = "string.rep('a', 30000):find('.-b')";
    for change in [delete, replace] {
        for work in [instructions, one_c_call] {
            let source = say!(
                "local registry = debug.getregistry()
                debug.sethook(function() end, 'l')
                {}
                coroutine.wrap(function() {} end)()",
                change,
                work
            );
            assert_reaches_the_step_limit(&source);
            let error = run_until_the_deadline(&source);
            assert_eq!(error.to_string(), crate::DEADLINE_MESSAGE, "{source}");
        }
    }
}

/// The first loop has an end after the deadline. So a state that does not stop
/// fails the test before the endless loop starts.
#[test]
fn m3_hook_gc_spin() {
    for work in ["for i = 1, 300000000 do end", "while true do end"] {
        let lose = format!(
            "local function lose(n) \
               for _ = 1, n do setmetatable({{}}, {{ __gc = function() {work} end }}) end \
             end"
        );
        for collect in [
            "lose(1) collectgarbage()",
            "lose(100) collectgarbage()",
            "lose(1) for i = 1, 40000 do local garbage = {} end",
            "coroutine.wrap(function() lose(1) collectgarbage() end)()",
            "lose(1) pcall(collectgarbage)",
            "setmetatable({}, { __gc = function() pcall(lose) end }) \
             debug.sethook(function() end, 'l') lose(1) collectgarbage()",
        ] {
            let source = say!("{} {}", lose, collect);
            assert_reaches_the_step_limit(&source);
            let error = run_until_the_deadline(&source);
            assert_eq!(error.to_string(), crate::DEADLINE_MESSAGE, "{source}");
        }
    }
}

#[test]
fn the_step_limit_stops_the_finalizers_that_run_when_a_state_closes() {
    let limits = RuntimeLimits {
        max_instructions: Some(50_000),
        ..super::TEST_LIMITS
    };
    let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
    super::run(
        &runtime,
        "kept = {} for i = 1, 100 do \
           kept[i] = setmetatable({}, { __gc = function() while true do end end }) \
         end",
    )
    .unwrap();
    drop(runtime);
}

/// The expected text is the output of the oracle.
#[test]
fn a_script_hook_gets_no_event_in_a_finalizer() {
    let events = filter_value(
        "local inside, events = false, 0 \
         debug.sethook(function() if inside then events = events + 1 end end, 'crl', 1) \
         setmetatable({}, { __gc = function() \
           inside = true for i = 1, 5000 do end inside = false \
         end }) \
         collectgarbage() \
         debug.sethook() \
         return events .. ' ' .. tostring(inside)",
    );
    assert_eq!(events, "0 false");
}

fn without_limits(mode: Mode, source: &str) -> LuaRuntime {
    let limits = RuntimeLimits {
        max_instructions: None,
        ..super::TEST_LIMITS
    };
    let runtime = LuaRuntime::with_limits(mode, limits).unwrap();
    super::run(&runtime, source).unwrap();
    runtime
}

/// The first loop has an end after the deadline. So a state that does not stop
/// fails the test before the endless loop starts.
#[test]
fn late_interrupt_coro() {
    for work in ["for i = 1, 300000000 do end", "while true do end"] {
        for (mode, create) in [
            (Mode::Restricted, "co = coroutine.create(work)"),
            (
                Mode::Restricted,
                "co = coroutine.create(function() coroutine.yield() work() end) \
                 coroutine.resume(co)",
            ),
            (
                Mode::Restricted,
                "co = coroutine.create(function() \
                   local inner = coroutine.create(work) \
                   coroutine.yield() \
                   coroutine.resume(inner) \
                 end) \
                 coroutine.resume(co)",
            ),
            (
                Mode::Full,
                "co = coroutine.create(work) debug.sethook(co, function() end, 'l')",
            ),
            (
                Mode::Full,
                "co = coroutine.create(work) debug.sethook(co, function() end, '', 7)",
            ),
        ] {
            let runtime = without_limits(mode, &say!("function work() {} end {}", work, create));
            let deadline = Instant::now() + Duration::from_millis(20);
            runtime.set_interrupt(Some(deadline), None).unwrap();
            let error = super::run(&runtime, "coroutine.resume(co)").unwrap_err();
            assert!(
                error.to_string().contains(crate::DEADLINE_MESSAGE),
                "{create}: {error}"
            );
        }
    }
}

#[test]
fn a_late_interrupt_keeps_the_hooks_of_a_script() {
    let runtime = without_limits(
        Mode::Full,
        "main, worker = 0, 0 \
         co = coroutine.create(function()\nlocal x = 1\nx = 2\nend) \
         debug.sethook(co, function() worker = worker + 1 end, 'l') \
         debug.sethook(function() main = main + 1 end, '', 100)",
    );
    let deadline = Instant::now() + Duration::from_secs(600);
    runtime.set_interrupt(Some(deadline), None).unwrap();
    let calls = eval(
        &runtime,
        "local before = main \
         for i = 1, 100000 do end \
         local counted = main - before \
         coroutine.resume(co) \
         return tostring(counted >= 900 and counted <= 1100) .. ' ' .. worker",
    );
    assert_eq!(calls, "true 3");
}

/// Each instruction of the loop is one count event of the program, so the
/// count of the script passes the range of a C `int` in a short time.
#[test]
fn a_script_hook_with_the_largest_count_runs_after_that_count() {
    let limits = RuntimeLimits {
        max_instructions: Some(u64::MAX),
        ..super::TEST_LIMITS
    };
    let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
    super::run(
        &runtime,
        "calls = 0 debug.sethook(function() calls = calls + 1 end, '', 2147483647)",
    )
    .unwrap();
    crate::bridge::count_each_instruction(runtime.lua());
    let calls = eval(&runtime, "for i = 1, 2200000 do end return calls");
    assert_eq!(calls, "1");
}

#[test]
fn a_script_hook_that_changes_the_locals_of_its_function_keeps_working() {
    let output = filter_value(
        r#"
        local changed, calls = 0, 0
        debug.sethook(function()
          calls = calls + 1
          if calls > 1 then return end
          for i = 1, 60 do
            local name, value = debug.getlocal(2, i)
            if not name then break end
            if type(value) == 'userdata' then
              debug.setlocal(2, i, 12345)
              changed = changed + 1
            end
          end
        end, '', 1)
        local sum = 0
        for i = 1, 2000 do sum = sum + i end
        debug.sethook()
        return changed .. ' ' .. sum .. ' ' .. tostring(calls > 2000)
        "#,
    );
    assert_eq!(output, "1 2001000 true");
}

#[test]
fn a_script_that_calls_the_finalizer_of_an_object_does_not_end_its_value() {
    let output = filter_value(
        r#"
        local str = pandoc.Str 'kept'
        local finalize = debug.getmetatable(str).__gc
        local results = { tostring(finalize(str)), tostring(finalize(io.stdout)) }
        setmetatable({}, { __gc = function() return finalize(str) end })
        setmetatable({}, { __gc = finalize })
        collectgarbage() collectgarbage()
        results[#results + 1] = str.text
        results[#results + 1] = tostring(pcall(finalize))
        return table.concat(results, ' ')
        "#,
    );
    assert_eq!(output, "true true kept true");
}

#[test]
fn an_object_with_the_metatable_of_another_type_has_no_type() {
    let output = filter_value(
        r#"
        local str, doc = pandoc.Str 'a', pandoc.layout.literal 'b'
        local str_mt, doc_mt = debug.getmetatable(str), debug.getmetatable(doc)
        debug.setmetatable(str, doc_mt)
        debug.setmetatable(doc, str_mt)
        local results = {
          tostring(pcall(pandoc.Para, { str })),
          tostring(pcall(function() return doc.text end)),
          tostring(pcall(function() doc.text = 'c' end)),
          tostring(pcall(pandoc.layout.render, doc)),
        }
        debug.setmetatable(str, str_mt)
        debug.setmetatable(doc, doc_mt)
        results[#results + 1] = str.text .. pandoc.layout.render(doc)
        return table.concat(results, ' ')
        "#,
    );
    assert_eq!(output, "false true false false ab");
}

#[test]
fn a_hook_record_is_used_only_by_its_own_type() {
    let output = filter_value(
        r#"
        local thread, victim, found = coroutine.running(), pandoc.Str 'other', 0
        debug.sethook(function() end, '', 1000000)
        for key, value in pairs(debug.getregistry()) do
          if type(key) == 'userdata' and type(value) == 'table' and getmetatable(value) == value
              and value[thread] then
            found = found + 1
            value[thread] = victim
          end
        end
        debug.sethook(function() end, '', 2000000)
        local _, _, count = debug.gethook()
        local value = type(debug.getuservalue(victim))
        debug.sethook()
        return found .. ' ' .. count .. ' ' .. value
        "#,
    );
    assert_eq!(output, "1 2000000 nil");
}

#[test]
fn the_metamethods_of_a_type_do_not_reach_the_properties_of_another_type() {
    let output = filter_value(
        r#"
        local keys = { 'text', 'columns', 'path', 'rows', 'level', 1 }
        local makers = {
          function() return pandoc.Str 'a' end,
          function() return pandoc.Header(2, 'h') end,
          function() return pandoc.types.Version '1.2' end,
          function() return pandoc.ReaderOptions { columns = 33 } end,
          function() return pandoc.WriterOptions { columns = 44 } end,
          function() return pandoc.zip.Entry('p', 'c') end,
          function() return pandoc.SimpleTable({}, {}, {}, {}, {}) end,
          function() return PANDOC_READER_OPTIONS end,
        }
        local function values(object)
          local result = {}
          for i, key in ipairs(keys) do
            local ok, value = pcall(function() return object[key] end)
            result[i] = ok and type(value) ~= 'table' and tostring(value) or type(value)
          end
          return table.concat(result, ' ')
        end
        local reads, writes = {}, {}
        for i, owner in ipairs(makers) do
          local mt = debug.getmetatable(owner())
          for j, maker in ipairs(makers) do
            local target = maker()
            if debug.getmetatable(target).__name ~= mt.__name then
              local before = values(target)
              for _, key in ipairs(keys) do
                local ok, value = pcall(mt.__index, target, key)
                local options = i ~= 1 and mt.__name:find 'Options' and debug.getmetatable(target).__name:find 'Options'
                if ok and value ~= nil and not options then reads[#reads + 1] = i .. j .. key end
                if not options then pcall(mt.__newindex, target, key, 'other') end
              end
              if values(target) ~= before then writes[#writes + 1] = i .. j end
            end
          end
        end
        return '[' .. table.concat(reads, ' ') .. '][' .. table.concat(writes, ' ') .. ']'
        "#,
    );
    assert_eq!(output, "[][]");
}

#[test]
fn an_object_that_a_finalizer_brings_back_has_no_type() {
    let output = filter_value(
        r#"
        local results = {}
        for _, make in ipairs {
          function() return pandoc.Str 'a' end,
          function() return pandoc.types.Version '1.2' end,
          function() return pandoc.WriterOptions {} end,
        } do
          local back
          local function lose()
            local object = make()
            setmetatable({}, { __gc = function() back = object end })
          end
          lose()
          collectgarbage() collectgarbage()
          results[#results + 1] = type(back)
          results[#results + 1] = tostring(pcall(function() back[1] = 5 end))
          results[#results + 1] = tostring(pcall(function() back.text = 'b' end))
          results[#results + 1] = tostring(pcall(pandoc.utils.stringify, back))
        end
        return table.concat(results, ' ')
        "#,
    );
    assert_eq!(output, ["userdata false false false"; 3].join(" "));
}

#[test]
fn a_callback_of_the_host_cannot_yield() {
    let output = filter_value(
        r#"
        local yield = coroutine.yield
        local function message(f, ...) return tostring(select(2, coroutine.wrap(pcall)(f, ...))) end
        local results = {
          message(pandoc.system.with_environment, { PROBE = 'inside' }, yield),
          tostring(os.getenv 'PROBE'),
          message(pandoc.log.silence, yield),
          pandoc.system.with_environment({ PROBE = 'inside' }, function() return os.getenv 'PROBE' end),
        }
        return table.concat(results, '|')
        "#,
    );
    let refused = "attempt to yield across a C-call boundary";
    assert_eq!(output, format!("{refused}|nil|{refused}|inside"));
}
