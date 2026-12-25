//! `debug.getlocal` and `debug.setlocal` reach each stack slot of a running
//! match. The state that the match needs is not in these slots.

use super::{eval, state};
use crate::Mode;

const HELPERS: &str = r#"
    local function light()
      local first, second = 0, string.rep('x', 64)
      local function holder() return first, second end
      return debug.upvalueid(holder, 1)
    end

    local function collect()
      collectgarbage() collectgarbage()
      local junk = {}
      for i = 1, 2000 do junk[i] = string.rep('\255', 500 + i) end
    end

    local FIRST, SECOND, LETTERS = 200, 201, 1000
    local expected = string.rep('a', LETTERS) .. 'b'

    -- Matches a pattern with a capture of `kind` for each letter. The capture
    -- for the letter `FIRST` calls `change(set, last)`. `set(slot, value)`
    -- changes a stack slot of the match, and `last` is its last slot.
    local function match(kind, change)
      local count = 0
      local function step()
        count = count + 1
        if count == FIRST then
          change(function(slot, value) debug.setlocal(5, slot, value) end,
            kind == 'match-time' and 7 or 6)
          collect()
        elseif count == SECOND then
          collect()
        end
      end
      local letter
      if kind == 'match-time' then
        letter = lpeg.C(1) * lpeg.Cmt(true, function(_, position) step() return position end)
      else
        letter = lpeg.C(1) / function(text) step() return text end
      end
      local captures = lpeg.Ct(letter ^ 0):match(string.rep('a', LETTERS) .. 'b')
      return #captures == #expected and table.concat(captures) == expected
    end

    local function clear(set, last)
      for slot = 1, last do set(slot, nil) end
    end
"#;

fn full(code: &str) -> String {
    eval(&state(Mode::Full), &format!("{HELPERS}{code}"))
}

#[test]
fn a_match_keeps_its_captures_when_a_script_clears_its_slots() {
    let result = full(
        "return tostring(match('match-time', clear)) .. ' ' .. tostring(match('function', clear))",
    );
    assert_eq!(result, "true true");
}

#[test]
fn a_match_does_not_use_a_value_that_a_script_puts_in_a_slot() {
    let result = full(
        r#"
        local wrong = {}
        for _, kind in ipairs({ 'match-time', 'function' }) do
          for name, value in pairs({
            light = light(), number = 12345, file = io.stdout, table = {}, text = 'text',
          }) do
            for slot = 1, 7 do
              local ok, result = pcall(match, kind, function(set, last)
                if slot <= last then set(slot, value) end
              end)
              if not ok or not result then
                wrong[#wrong + 1] = table.concat({ kind, name, slot, tostring(result) }, ' ')
              end
            end
          end
        end
        table.sort(wrong)
        return table.concat(wrong, '\n')
        "#,
    );
    assert_eq!(result, "");
}

#[test]
fn a_match_keeps_its_backtrack_stack_when_a_script_changes_its_slots() {
    let result = full(
        r#"
        lpeg.setmaxstack(10000)
        local results = {}
        for _, value in ipairs({ false, light(), io.stdout }) do
          local p = lpeg.P {
            lpeg.P 'a' * lpeg.V(1) * lpeg.C 'c' + lpeg.Cmt('b', function(_, position)
              for slot = 1, 7 do debug.setlocal(2, slot, value or nil) end
              collect()
              return position
            end),
          }
          local captures = table.pack(p:match(string.rep('a', 1000) .. 'b' .. string.rep('c', 1000)))
          results[#results + 1] = captures.n .. captures[captures.n]
        end
        return table.concat(results, ' ')
        "#,
    );
    assert_eq!(result, "1000c 1000c 1000c");
}

#[test]
fn a_match_in_a_match_has_its_own_state() {
    let result = full(
        r#"
        local fail = lpeg.Ct((lpeg.C(1) * lpeg.Cmt(true, function(_, position)
          if position == 300 then error('inner', 0) end
          return position
        end)) ^ 0)
        local errors = {}
        local captures = match('match-time', function(set, last)
          assert(match('function', clear))
          errors[1] = select(2, pcall(fail.match, fail, string.rep('a', 1000)))
          errors[2] = select(2, coroutine.resume(coroutine.create(function()
            assert(match('match-time', clear))
            fail:match(string.rep('a', 1000))
          end)))
          errors[3] = select(2, pcall(coroutine.wrap(function()
            lpeg.Cmt(1, coroutine.yield):match 'a'
          end)))
          for slot = 1, last do set(slot, nil) end
        end)
        return tostring(captures) .. '|' .. table.concat(errors, '|')
        "#,
    );
    assert_eq!(
        result,
        "true|inner|inner|attempt to yield across a C-call boundary"
    );
}

#[test]
fn a_match_that_ends_with_an_error_releases_its_memory() {
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let result = eval(
            &state(mode),
            r#"
            local subject = string.rep('a', 30000) .. 'b'
            local fail = lpeg.C(lpeg.P 'a') ^ 0 * lpeg.Cmt('b', function() error('end', 0) end)
            local ends = 0
            collectgarbage 'stop'
            for i = 1, 200 do
              local ok, message = pcall(fail.match, fail, subject)
              if not ok and message == 'end' then ends = ends + 1 end
            end
            return ends
            "#,
        );
        assert_eq!(result, "200", "{mode:?}");
    }
}

#[test]
fn the_memory_limit_stops_the_growth_of_a_backtrack_stack() {
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let result = eval(
            &state(mode),
            r#"
            lpeg.setmaxstack(20000000)
            local p = lpeg.P { 'a' * lpeg.V(1) * 'c' + 'b' }
            local ok, message = pcall(p.match, p, string.rep('a', 4000000))
            return tostring(ok) .. ' ' .. message .. ' ' .. p:match 'aabcc'
            "#,
        );
        assert_eq!(result, "false not enough memory 6", "{mode:?}");
    }
}

#[test]
fn a_pattern_with_a_replaced_table_of_values_gives_an_error() {
    let result = full(
        r#"
        local results = {}
        for _, value in ipairs({ 12345, light(), io.stdout, 'text' }) do
          local p = lpeg.C(1) / { a = 'value' }
          p:match 'a'
          debug.setuservalue(p, value, 1)
          local ok, message = pcall(p.match, p, 'a')
          results[#results + 1] = tostring(ok) .. ' ' .. tostring(message)
        end
        return table.concat(results, '\n')
        "#,
    );
    assert_eq!(
        result,
        ["false the pattern has no valid table of values"; 4].join("\n")
    );
}

#[test]
fn a_string_capture_reads_its_format_again_after_a_script_ran() {
    let result = full(
        r#"
        local p
        p = lpeg.P(lpeg.C 'a' / function(text)
          local values = debug.getuservalue(p, 1)
          for key, value in pairs(values) do
            if type(value) == 'string' then values[key] = nil end
          end
          for slot = 1, 6 do debug.setlocal(2, slot, nil) end
          collect()
          return text
        end) / (string.rep('<', 50) .. '%1' .. string.rep('>', 50))
        return p:match 'a'
        "#,
    );
    assert_eq!(result, format!("{}a", "<".repeat(50)));
}

#[test]
fn a_userdata_with_the_metatable_of_the_code_is_not_code() {
    let result = full(
        r#"
        local p, file = lpeg.P 'a', io.tmpfile()
        p:match 'a'
        local code = debug.getuservalue(p, 2)
        debug.setmetatable(file, debug.getmetatable(code) or {})
        debug.setuservalue(p, file, 2)
        local ok, message = pcall(p.match, p, 'a')
        return tostring(ok) .. ' ' .. tostring(message)
        "#,
    );
    assert_eq!(result, "false the pattern has no valid code");
}
