use super::{eval, state};
use crate::Mode;

#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_nests_c_calls_of_lua_on_a_small_stack() {
    const SCRIPT: &str = r#"
        local function outcome(ok, message)
          if ok then return 'no error' end
          message = tostring(message)
          local prefix = message:match('^handled') and 'handled ' or ''
          return prefix .. (message:match('C stack overflow')
            or message:match('subcapture nesting too deep') or message)
        end
        local shapes = {}
        local function shape(name, start) shapes[#shapes + 1] = {name, start} end
        shape('match', function()
          local nest
          local cmt = lpeg.Cmt(lpeg.P(true), function() nest() return true end)
          function nest() lpeg.match(cmt, '') end
          return pcall(nest)
        end)
        shape('captures', function()
          local nest
          local p = lpeg.P(true)
          for _ = 1, 150 do p = lpeg.C(p) end
          p = lpeg.Cmt(p, function() nest() return true end)
          function nest() lpeg.match(p, '') end
          return pcall(nest)
        end)
        shape('gsub', function()
          local function nest() return (string.gsub('a', 'a', nest)) end
          return pcall(nest)
        end)
        shape('sort', function()
          local function nest() table.sort({2, 1}, function() nest() return false end) end
          return pcall(nest)
        end)
        shape('coroutine', function()
          local function nest() coroutine.wrap(nest)() end
          return pcall(nest)
        end)
        shape('handler', function()
          local nest
          local cmt = lpeg.Cmt(lpeg.P(true), function() nest() return true end)
          function nest() lpeg.match(cmt, '') end
          return xpcall(nest, function(message) return 'handled ' .. message end)
        end)
        local results = {}
        for _, entry in ipairs(shapes) do
          results[#results + 1] = entry[1] .. ' ' .. outcome(entry[2]())
        end
        return table.concat(results, '\n')
        "#;
    if !super::host::in_child() {
        return;
    }
    let stack = super::stack_or_rust_min_stack(2 << 20, 8 << 20);
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        let result = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || eval(&state(mode), SCRIPT))
            .unwrap()
            .join()
            .unwrap();
        println!("{mode:?}\n{result}");
    }
}

#[test]
fn nested_c_calls_of_lua_stop_before_the_stack_of_the_thread_ends() {
    let output = super::host::run_child_test(
        "tests::cstack::child_nests_c_calls_of_lua_on_a_small_stack",
        &[],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected = |captures: &str| {
        say!(
            "match C stack overflow\n\
            captures {}\n\
            gsub C stack overflow\n\
            sort C stack overflow\n\
            coroutine C stack overflow\n\
            handler handled C stack overflow\n",
            captures
        )
    };
    for mode in ["Restricted", "Sandboxed"] {
        assert!(
            ["C stack overflow", "subcapture nesting too deep"]
                .iter()
                .any(|captures| stdout.contains(&format!("{mode}\n{}", expected(captures)))),
            "{stdout}"
        );
    }
}

#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_calls_host_functions_at_the_end_of_a_small_stack() {
    const SCRIPT: &str = r#"
        local shapes = {
          {'emph', pandoc.Str('x'), function(x) return pandoc.Emph({x}) end},
          {'note', pandoc.Str('x'), function(x) return pandoc.Note({pandoc.Para({x})}) end},
          {'div', pandoc.Plain({pandoc.Str('x')}), function(x) return pandoc.Div({x}) end},
          {'list', pandoc.Plain({pandoc.Str('x')}), function(x) return pandoc.BulletList({{x}}) end},
          {'table', pandoc.Plain({pandoc.Str('x')}), function(x)
            return pandoc.utils.from_simple_table(pandoc.SimpleTable({}, {'AlignDefault'}, {0}, {{}}, {{{x}}}))
          end},
        }
        function Pandoc(doc)
          local calls = {}
          local depths = {}
          for _, shape in ipairs(shapes) do
            local name, deep, wrap = shape[1], shape[2], shape[3]
            local depth = 0
            while depth < 4096 do
              local ok, next = pcall(wrap, deep)
              if not ok then break end
              deep, depth = next, depth + 1
            end
            depths[#depths + 1] = name .. ' ' .. depth
            local copy = deep:clone()
            local encoded = pandoc.json.encode(deep)
            local add = function(call, f) calls[#calls + 1] = {name .. ' ' .. call, f} end
            add('stringify', function() return pandoc.utils.stringify(deep) end)
            add('walk', function() return deep:walk({Str = function(s) return s end}) end)
            add('clone', function() return deep:clone() end)
            add('equal', function() return deep == copy end)
            add('encode', function() return pandoc.json.encode(deep) end)
            add('decode', function() return pandoc.json.decode(encoded) end)
            add('show', function() return #tostring(deep) end)
          end
          local outcomes = {}
          local nest
          local cmt = lpeg.Cmt(lpeg.P(true), function()
            pcall(nest)
            for _, call in ipairs(calls) do
              local ok, result = pcall(call[2])
              local text = ok and 'ok' or tostring(result):match('C stack overflow')
                or tostring(result):match('error in error handling') or tostring(result)
              outcomes[call[1] .. ' ' .. text] = true
            end
            return true
          end)
          function nest() lpeg.match(cmt, '') end
          nest()
          local lines = {}
          for line in pairs(outcomes) do lines[#lines + 1] = line end
          table.sort(lines)
          return pandoc.Pandoc({pandoc.Para({pandoc.Str(table.concat(depths, ', ') .. '; ' .. table.concat(lines, ', '))})})
        end
        "#;
    if !super::host::in_child() {
        return;
    }
    let stack = super::stack_or_rust_min_stack(2 << 20, 8 << 20);
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let mut environment = super::environment();
        environment.mode = mode;
        let result = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || {
                let mut doc = weavon_ast::Pandoc::default();
                let filter = crate::LuaFilter {
                    path: "deep.lua",
                    source: SCRIPT.as_bytes(),
                };
                crate::apply_filter(
                    &mut doc,
                    &filter,
                    &environment,
                    &mut weavon_core::Context::pure(),
                )
                .map(|()| format!("{:?}", doc.blocks))
            })
            .unwrap()
            .join()
            .unwrap();
        println!("{mode:?} {result:?}");
    }
}

#[test]
fn host_functions_at_the_end_of_a_small_stack_give_a_result_or_a_lua_error() {
    let output = super::host::run_child_test(
        "tests::cstack::child_calls_host_functions_at_the_end_of_a_small_stack",
        &[],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for mode in ["Full", "Restricted", "Sandboxed"] {
        let line = stdout
            .lines()
            .find(|line| line.contains(&format!("{mode} Ok(")))
            .unwrap_or_else(|| panic!("{mode}: {stdout}"));
        for shape in ["emph", "note", "div", "list", "table"] {
            for call in [
                "stringify",
                "walk",
                "clone",
                "equal",
                "encode",
                "decode",
                "show",
            ] {
                assert!(line.contains(&say!("{} {} ok", shape, call)), "{line}");
            }
        }
    }
}
