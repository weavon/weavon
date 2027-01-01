use super::{error_text, eval, run, state};
use crate::{INSTRUCTION_LIMIT_MESSAGE, LuaRuntime, Mode, RuntimeLimits};

#[test]
fn a_script_of_a_restricted_mode_cannot_reach_the_pattern_metatable() {
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        assert_eq!(
            eval(&state(mode), "return tostring(getmetatable(lpeg.P'a'))"),
            "false",
            "{mode:?}"
        );
    }
}

#[test]
fn a_pattern_that_a_finalizer_brings_back_keeps_its_code() {
    let result = eval(
        &state(Mode::Full),
        r#"
        local mt = getmetatable(lpeg.P'a')
        local functions = {}
        for key, value in pairs(mt) do
          if type(value) == 'function' then functions[key] = value end
        end
        local body = lpeg.P'x' * lpeg.C(lpeg.P'y'^1)
        local back
        local function each_function(p)
          for _, f in pairs(functions) do pcall(f, p) end
          local churn = {}
          for i = 1, 200 do churn[i] = string.rep('\255', 16 + i % 32) end
          collectgarbage()
        end
        mt.__gc = function(p) back = p end
        do
          local p = lpeg.Cmt(body, function(_, position, capture)
            if back then each_function(back) end
            return position, capture
          end)
          assert(p:match('xy') == 'y')
        end
        collectgarbage()
        collectgarbage()
        mt.__gc = functions.__gc
        assert(back, 'the finalizer did not run')
        return back:match('xyyy') .. ' ' .. back:match('xyy')
        "#,
    );
    assert_eq!(result, "yyy yy");
}

#[test]
fn a_pattern_from_a_table_with_weak_keys_matches_or_is_gone() {
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let result = eval(
            &state(mode),
            r#"
            local collecting, current = false, nil
            local function make()
              return lpeg.Cmt(lpeg.P'x', function(_, position)
                if collecting then
                  local mt = getmetatable(current)
                  local gc = type(mt) == 'table' and rawget(mt, '__gc')
                  if gc then pcall(gc, current) end
                  for i = 1, 50 do
                    collectgarbage('step', 0)
                    local churn = {}
                    for j = 1, 20 do churn[j] = string.rep('\255', 40 + j) end
                  end
                end
                return position
              end) * lpeg.C(lpeg.P'y'^1)
            end
            local rounds = 0
            for round = 1, 60 do
              local keys = setmetatable({}, {__mode = 'k'})
              local values = setmetatable({}, {__mode = 'v'})
              do
                local p = make()
                assert(p:match('xy') == 'y')
                keys[p] = true
                values[1] = p
              end
              for step = 1, 2000 do
                collectgarbage('step', 0)
                if values[1] == nil then break end
              end
              local q = next(keys)
              if values[1] == nil and q ~= nil then
                collecting, current = true, q
                assert(q:match('xyy') == 'yy')
                collecting, current = false, nil
              end
              rounds = round
            end
            return rounds
            "#,
        );
        assert_eq!(result, "60", "{mode:?}");
    }
}

#[test]
fn a_pattern_with_a_replaced_code_value_gives_an_error_or_compiles_again() {
    let result = eval(
        &state(Mode::Full),
        r#"
        local p = lpeg.C(lpeg.P'a'^1)
        assert(p:match('aa') == 'aa')
        local results = {}
        for _, value in ipairs({io.stdout, lpeg.P'b', {}, 'text', 1, true}) do
          debug.setuservalue(p, value, 2)
          local ok, message = pcall(lpeg.match, p, 'aa')
          results[#results + 1] = tostring(ok)
          assert(not ok and message:find('the pattern has no valid code', 1, true), message)
        end
        debug.setuservalue(p, nil, 2)
        results[#results + 1] = p:match('aaa')
        local q
        q = lpeg.Cmt(lpeg.P'a', function(_, position)
          debug.setuservalue(q, nil, 2)
          collectgarbage()
          collectgarbage()
          return position
        end) * lpeg.C(lpeg.P'b'^1)
        results[#results + 1] = q:match('abb')
        results[#results + 1] = q:match('abbb')
        return table.concat(results, ' ')
        "#,
    );
    assert_eq!(result, "false false false false false false aaa bb bbb");
}

/// LPeg keeps the size of a pattern tree in a C `int` (`newtree` in
/// `lptree.c`).
#[test]
fn a_pattern_too_large_for_lpeg_gives_a_lua_error() {
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        let runtime = state(mode);
        for code in [
            "return lpeg.P'pq' ^ ((1 << 30) + 5)",
            "return lpeg.P'q' ^ -((1 << 30) + 3)",
            "return lpeg.P(-(1 << 31))",
            "local p = lpeg.P(string.rep('x', 3 << 19)) \
             local g = {'r1'} for i = 1, 700 do g['r' .. i] = p end \
             return lpeg.P(g)",
        ] {
            let text = eval(
                &runtime,
                &say!(
                    "local ok, e = pcall(function() {} end) \
                     return tostring(ok) .. ' ' .. tostring(e)",
                    code
                ),
            );
            assert!(
                text.starts_with("false ") && text.contains("pattern too large"),
                "{mode:?} {code}: {text}"
            );
            assert_eq!(
                eval(&runtime, "return lpeg.match(lpeg.C(lpeg.P'q'^1), 'qq')"),
                "qq"
            );
        }
    }
}

#[test]
fn a_pattern_nested_too_deep_gives_a_lua_error_on_a_small_stack() {
    const SCRIPT: &str = r#"
        local function nest(n, f)
          if n == 0 then return f() end
          local ok, result = pcall(nest, n - 1, f)
          assert(ok, result)
          return result
        end
        local function match(p) return lpeg.match(p, '') end
        lpeg.setmaxstack(10000)
        local shapes = {
          {'capture', function(p) return lpeg.C(p) end, match},
          {'choice', function(p) return lpeg.P'ab' + p end,
           function(p) return lpeg.match(p^0, '') end},
          {'grammar', function(p) return lpeg.P{p * 'g'} end, match},
          {'rule', function(p) return (p * 'a') + 'b' end,
           function(p) return lpeg.P{p} end},
          {'loop', function(p) return p * 'a' end, function(p) return p^1 end},
          {'behind', function(p) return p * #lpeg.P'a' end, lpeg.B},
          {'keys', function(p) return lpeg.Cc(true) * (p + 'x') end,
           function(p) return p end},
        }
        return nest(180, function()
          local results = {}
          for _, shape in ipairs(shapes) do
            local name, step, walk = shape[1], shape[2], shape[3]
            local p, walked, next_walk, message = lpeg.P'x', 0, 25, 'none'
            for size = 1, 102400 do
              local ok, q = pcall(step, p)
              if not ok then message = tostring(q) break end
              p = q
              if size == next_walk then
                local done, e = pcall(walk, p)
                if not done then message = tostring(e) break end
                walked, next_walk = size, next_walk * 2
              end
            end
            results[#results + 1] = name .. ' ' .. walked .. ' ' .. message
          end
          return table.concat(results, '\n')
        end)
        "#;
    let stack_that_ends_each_walk = if cfg!(debug_assertions) {
        3 << 19
    } else {
        1 << 19
    };
    let stack = super::stack_or_rust_min_stack(stack_that_ends_each_walk, 6 << 20);
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        let result = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || eval(&state(mode), SCRIPT))
            .unwrap()
            .join()
            .unwrap();
        for line in result.lines() {
            let mut fields = line.splitn(3, ' ');
            let (name, walked, message) = (
                fields.next().unwrap(),
                fields.next().unwrap().parse::<u32>().unwrap(),
                fields.next().unwrap(),
            );
            let least = if name == "grammar" { 50 } else { 800 };
            assert!(
                walked >= least && message.ends_with("pattern nesting too deep"),
                "{mode:?} {line}"
            );
        }
    }
}

/// `GHCRTS=-M3g $WEAVON_ORACLE_PANDOC lua FILE` gives `true nil` for each
/// depth here, on a main thread with a stack of the size of the thread of
/// the test.
#[test]
fn a_pattern_as_deep_as_pandoc_compiles_also_compiles() {
    const SCRIPT: &str = r#"
        local results = {}
        for _, depth in ipairs({3000, 3999, 20000}) do
          local p = lpeg.P'a'
          for _ = 1, depth do p = lpeg.C(p) end
          local ok, value = pcall(lpeg.match, p, 'b')
          results[#results + 1] = depth .. ' ' .. tostring(ok) .. ' ' .. tostring(value)
        end
        return table.concat(results, '\n')
        "#;
    let stack = super::stack_or_rust_min_stack(8 << 20, usize::MAX);
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        let result = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || eval(&state(mode), SCRIPT))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(
            result, "3000 true nil\n3999 true nil\n20000 true nil",
            "{mode:?}"
        );
    }
}

/// The oracle also compiles this pattern.
#[test]
fn a_pattern_of_many_nested_captures_compiles_on_the_stack_of_a_library_caller() {
    const SCRIPT: &str = r#"
        local p = lpeg.P'a'
        for _ = 1, 7500 do p = lpeg.C(p) end
        return tostring(lpeg.match(p, 'b'))
        "#;
    let stack = super::stack_or_rust_min_stack(2 << 20, 8 << 20);
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        let result = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || eval(&state(mode), SCRIPT))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(result, "nil", "{mode:?}");
    }
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_handles_the_error_of_a_deep_pattern_with_nested_calls() {
    const SCRIPT: &str = r#"
        local function nested(n)
          if n == 0 then return 'handled' end
          return (string.gsub('a', 'a', function() return nested(n - 1) end))
        end
        local p, size = lpeg.P'a', 0
        for _, stop in ipairs({1000, 2000, 4000, 8000, 16000, 32000, 64000, 128000}) do
          while size < stop do p, size = lpeg.C(p), size + 1 end
          local ok, message = xpcall(lpeg.match,
            function(m) return nested(190) .. ' ' .. m end, p, 'b')
          if not ok then return message end
        end
        return 'no error'
        "#;
    if !super::host::in_child() {
        return;
    }
    let result = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| eval(&state(Mode::Sandboxed), SCRIPT))
        .unwrap()
        .join()
        .unwrap();
    println!("{result}");
}

#[cfg(unix)]
#[test]
fn the_error_of_a_deep_pattern_leaves_the_stack_to_the_message_handler() {
    let output = super::host::run_child_test(
        "tests::lpeg::child_handles_the_error_of_a_deep_pattern_with_nested_calls",
        &[],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("handled pattern nesting too deep\n"),
        "{stdout}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_collects_garbage_during_a_deep_pattern_walk() {
    const SCRIPT: &str = r#"
        local depth, nested = 0
        nested = lpeg.Cmt(lpeg.P(true), function()
          if depth < 100 then
            depth = depth + 1
            lpeg.match(nested, '')
            depth = depth - 1
          end
          return true
        end)
        lpeg.match(nested, '')
        local mt, runs, arm = {}, 0, 0
        mt.__gc = function()
          if arm > 0 then arm = arm - 1 setmetatable({}, mt) end
          lpeg.match(nested, '')
          runs = runs + 1
        end
        local p, size, good = lpeg.P'a', 0, nil
        for _, stop in ipairs({1000, 2000, 4000, 8000, 16000, 32000, 64000, 128000}) do
          while size < stop do p, size = lpeg.C(p), size + 1 end
          if not pcall(lpeg.match, p, 'b') then break end
          good = {p, size}
        end
        p, size, good = good[1], good[2], nil
        repeat
          for _ = 1, 500 do p, size = lpeg.C(p), size + 1 end
        until not pcall(lpeg.match, p, 'b')
        local last = 2 * (size - 1000)
        while size < last do p, size = lpeg.C(p), size + 1 end
        collectgarbage()
        collectgarbage('generational', 1, 100)
        collectgarbage('stop')
        arm = 20
        for _ = 1, 20 do setmetatable({}, mt) end
        collectgarbage('restart')
        local ok, message = pcall(lpeg.match, p, 'b')
        collectgarbage()
        return message .. ' ' .. tostring(runs > 0)
        "#;
    if !super::host::in_child() {
        return;
    }
    let result = std::thread::Builder::new()
        .stack_size(super::stack_or_rust_min_stack(4 << 20, 8 << 20))
        .spawn(|| eval(&state(Mode::Full), SCRIPT))
        .unwrap()
        .join()
        .unwrap();
    println!("{result}");
}

#[cfg(unix)]
#[test]
fn a_finalizer_does_not_run_on_the_stack_of_a_pattern_walk() {
    let output = super::host::run_child_test(
        "tests::lpeg::child_collects_garbage_during_a_deep_pattern_walk",
        &[],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("pattern nesting too deep true\n"),
        "{stdout}"
    );
}

#[test]
fn a_walk_of_a_pattern_tree_counts_against_the_instruction_limit() {
    let limits = RuntimeLimits {
        max_instructions: Some(20_000_000),
        max_memory: Some(64 << 20),
    };
    let grammar = |last: &str| {
        format!(
            "local g = {{'x1'}} \
             for i = 1, 48 do \
               g['x' .. i] = lpeg.V('x' .. (i + 1)) * lpeg.V('x' .. (i + 1)) \
             end \
             g.x49 = {last}"
        )
    };
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        for code in [
            say!("{} return lpeg.P(g)", grammar("lpeg.P(true)")),
            say!("{} return lpeg.B(lpeg.P(g))", grammar("lpeg.P'y'")),
        ] {
            let runtime = LuaRuntime::with_limits(mode, limits).unwrap();
            let text = error_text(run(&runtime, &code));
            assert!(
                text.contains(INSTRUCTION_LIMIT_MESSAGE),
                "{mode:?} {code}: {text}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_matches_nested_captures_in_new_coroutines() {
    const SCRIPT: &str = r#"
        local p = lpeg.P'a'
        for _ = 1, 150 do p = lpeg.C(p) end
        local results = {}
        for _ = 1, 20 do
          local values = table.pack(coroutine.wrap(lpeg.match)(p, 'a'))
          results[#results + 1] = values.n .. ' '
            .. tostring(table.concat(values, '', 1, values.n) == string.rep('a', 150))
          collectgarbage()
        end
        return table.concat(results, ' ', 1, 2)
        "#;
    if !super::host::in_child() {
        return;
    }
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        println!("{mode:?} {}", eval(&state(mode), SCRIPT));
    }
}

/// A new coroutine starts with a Lua stack of `BASIC_STACK_SIZE` slots
/// (`lstate.h` and `stack_init` in `lstate.c`).
#[cfg(unix)]
#[test]
fn a_match_of_nested_captures_gives_each_value_in_a_new_coroutine() {
    let output = super::host::run_child_test(
        "tests::lpeg::child_matches_nested_captures_in_new_coroutines",
        &[],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for mode in ["Restricted", "Sandboxed"] {
        assert!(
            stdout.contains(&say!("{} 150 true 150 true\n", mode)),
            "{stdout}"
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_matches_utf_r_ranges_out_of_range() {
    const SCRIPT: &str = r#"
        local lines = {}
        for _, range in ipairs {
          {0, 0x80000000}, {0x100000041, 0x100000041}, {-2, -1}, {0x80, 0x110000},
          {-65535, -1}, {0x80, -256},
        } do
          local ok, p = pcall(lpeg.utfR, range[1], range[2])
          local line = ok and 'pattern' or p:match("%(.*%)")
          if ok then
            for _, q in ipairs { p, p + lpeg.P'z', lpeg.P'z' + p, p^1 } do
              for _, subject in ipairs { 'A', '\0', 'z', '\xff' } do
                line = line .. ' ' .. tostring(lpeg.match(q, subject))
              end
            end
          end
          lines[#lines + 1] = line
        end
        local any = lpeg.utfR(0, 0x10ffff) + lpeg.P'a'
        lines[#lines + 1] = any:match('\u{10FFFF}') .. ' '
          .. lpeg.utfR(0x80, 0x7ff):match('\u{7FF}')
        return table.concat(lines, '\n')
        "#;
    if !super::host::in_child() {
        return;
    }
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        println!("{mode:?}\n{}", eval(&state(mode), SCRIPT));
    }
}

/// Lines 1 to 4 and the last line are the output of Pandoc 3.14. Pandoc
/// stops with a segmentation fault on the ranges of lines 5 and 6.
#[cfg(unix)]
#[test]
fn utf_r_gives_the_result_of_pandoc_for_a_code_point_out_of_range() {
    const LINES: &str = "\
pattern nil 2 nil nil nil 2 2 nil nil 2 2 nil nil 2 nil nil
pattern 2 nil nil nil 2 nil 2 nil 2 nil 2 nil 2 nil nil nil
pattern nil nil nil nil nil nil 2 nil nil nil 2 nil nil nil nil nil
(invalid code point)
pattern nil nil nil nil nil nil 2 nil nil nil 2 nil nil nil nil nil
pattern nil nil nil nil nil nil 2 nil nil nil 2 nil nil nil nil nil
5 3
";
    let output =
        super::host::run_child_test("tests::lpeg::child_matches_utf_r_ranges_out_of_range", &[]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    for mode in ["Full", "Restricted", "Sandboxed"] {
        assert!(stdout.contains(&format!("{mode}\n{LINES}")), "{stdout}");
    }
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_evaluates_deep_substitutions_on_a_small_stack() {
    const SCRIPT: &str = r#"
        lpeg.setmaxstack(1000000)
        local substitution = lpeg.P{ 'S', S = lpeg.Cs('(' * lpeg.V'S' * ')' + 'a') }
        local format = lpeg.P{ 'S', S = (('(' * lpeg.V'S' * ')') + lpeg.C'a') / '%1' }
        local results = {}
        for _, depth in ipairs {150, 100000} do
          local subject = ('('):rep(depth) .. 'a' .. (')'):rep(depth)
          for _, p in ipairs {substitution, format} do
            local ok, value = pcall(lpeg.match, p, subject)
            results[#results + 1] = ok and (value == subject and 'kept' or value)
              or (tostring(value):match('subcapture nesting too deep') or value)
          end
        end
        return table.concat(results, ' ')
        "#;
    if !super::host::in_child() {
        return;
    }
    let stack = super::stack_or_rust_min_stack(2 << 20, 8 << 20);
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let result = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || eval(&state(mode), SCRIPT))
            .unwrap()
            .join()
            .unwrap();
        println!("{mode:?} {result}");
    }
}

#[cfg(unix)]
#[test]
fn deep_substitutions_give_a_lua_error_on_a_small_stack() {
    let output = super::host::run_child_test(
        "tests::lpeg::child_evaluates_deep_substitutions_on_a_small_stack",
        &[],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for mode in ["Full", "Restricted", "Sandboxed"] {
        assert!(
            stdout.contains(&say!(
                "{} kept a subcapture nesting too deep subcapture nesting too deep\n",
                mode
            )),
            "{stdout}"
        );
    }
}

/// Pandoc 3.14 gives a result for string and substitution captures at the depth
/// of this test. LPeg refuses other captures that nest deeper than MAXRECLEVEL.
#[test]
fn deep_string_and_substitution_captures_give_the_result_of_pandoc() {
    const SCRIPT: &str = r#"
        lpeg.setmaxstack(1000000)
        local substitution = lpeg.P{ 'S', S = lpeg.Cs('(' * lpeg.V'S' * ')' + 'a') }
        local format = lpeg.P{ 'S', S = (('(' * lpeg.V'S' * ')') + lpeg.C'a') / '%1' }
        local nested = lpeg.P{ 'S', S = lpeg.C('(' * lpeg.V'S' * ')' + 'a') }
        local subject = ('('):rep(10000) .. 'a' .. (')'):rep(10000)
        local results = {}
        for _, p in ipairs {substitution, format} do
          local ok, value = pcall(lpeg.match, p, subject)
          results[#results + 1] = ok and #value or value
        end
        local _, message = pcall(lpeg.match, nested, ('('):rep(250) .. 'a' .. (')'):rep(250))
        results[#results + 1] = message:match('subcapture nesting too deep') or message
        return table.concat(results, ' ')
        "#;
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let result = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || eval(&state(mode), SCRIPT))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(result, "20001 1 subcapture nesting too deep", "{mode:?}");
    }
}

#[test]
fn the_compilation_of_a_long_sequence_counts_its_work() {
    let limits = RuntimeLimits {
        max_instructions: Some(2_000_000_000),
        max_memory: Some(128 << 20),
    };
    let runtime = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
    let lua = runtime.lua();
    let compile: mlua::Function = lua
        .load(
            "local p = lpeg.P'x' for _ = 1, 5000 do p = p * 'y' end \
             return function() return lpeg.match(p, 'x') end",
        )
        .eval()
        .unwrap();
    let steps = || {
        lua.app_data_ref::<std::rc::Rc<crate::runtime::VmControl>>()
            .unwrap()
            .steps_charged()
    };
    let before = steps();
    compile.call::<()>(()).unwrap();
    let charged = steps() - before;
    assert!(
        charged >= 1_000_000,
        "the compilation charged {charged} steps"
    );
}

#[test]
#[ignore = "a time measurement, which the ignored-tests check of scripts/gate.py runs"]
fn a_match_time_capture_drops_its_values_in_linear_time() {
    let runtime = state(Mode::Full);
    let seconds = |size: usize| -> f64 {
        eval(
            &runtime,
            &say!(
                "local inner = lpeg.Cmt(lpeg.P'x', function(_, i) return i, 1 end) \
                 local outer = lpeg.Cmt(inner^0, function() return true end) \
                 local subject, best = ('x'):rep({}), math.huge \
                 for _ = 1, 5 do \
                   local start = os.clock() lpeg.match(outer, subject) \
                   best = math.min(best, os.clock() - start) \
                 end \
                 return best",
                size
            ),
        )
        .parse()
        .unwrap()
    };
    let small = seconds(3000);
    let large = seconds(30000);
    assert!(
        large < 30.0 * small.max(0.0001),
        "{small} s for 3000 values, {large} s for 30000"
    );
}

#[test]
fn a_compilation_without_memory_gives_a_memory_error() {
    let limits = RuntimeLimits {
        max_instructions: Some(2_000_000_000),
        max_memory: Some(64 << 20),
    };
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        let runtime = LuaRuntime::with_limits(mode, limits).unwrap();
        let result = eval(
            &runtime,
            r#"
            local p = lpeg.P(('x'):rep(1 << 20))
            local filler = {}
            repeat
              filler[#filler + 1] = ('y'):rep(1 << 18)
              collectgarbage()
            until collectgarbage('count') >= (61 << 10)
            local handled = false
            local ok, message = xpcall(lpeg.match, function(m) handled = true return m end, p, 'x')
            filler = nil
            return tostring(ok) .. ' ' .. tostring(message) .. ' ' .. tostring(handled)
            "#,
        );
        assert_eq!(result, "false not enough memory false", "{mode:?}");
    }
}
