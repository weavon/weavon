//! Tests of `pandoc.write_classic`, `pandoc.utils.documentation` and
//! `pandoc.cli.repl`. Each expected text is the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> for the same script with `pandoc lua`. For
//! the REPL, it is the output of `pandoc lua` with the same lines on standard
//! input. The one exception is the text of a documentation entry, which is
//! Weavon's own wording.

use mlua::Lua;
use weavon_ast::{MetaValue, Pandoc};
use weavon_core::Context;

use super::environment;
use crate::repl::{DeferredStdout, banner, banner_text};
use crate::{LuaFilter, Mode, apply_filter};

/// Runs `code`, the body of a Lua function that returns a string, in a
/// filter of `mode`, and returns the string.
fn probe(mode: Mode, code: &str) -> String {
    let source = format!(
        "return {{ {{ Pandoc = function(d) local function body() {code}\nend \
         d.meta.r = pandoc.MetaString(body()) return d end }} }}"
    );
    let filter = LuaFilter {
        path: "classic.lua",
        source: source.as_bytes(),
    };
    let mut environment = environment();
    environment.mode = mode;
    environment.readers = weavon::formats::reader;
    environment.writers = weavon::formats::writer;
    let mut doc = Pandoc::default();
    apply_filter(&mut doc, &filter, &environment, &mut Context::pure()).unwrap();
    match doc.meta.0.get("r") {
        Some(MetaValue::MetaString(text)) => text.to_string(),
        other => panic!("no result: {other:?}"),
    }
}

fn full(code: &str) -> String {
    probe(Mode::Full, code)
}

/// Each block and inline kind, the metadata and the attributes.
const ALL_ELEMENTS: &str = r###"local names = {'Str','Space','SoftBreak','LineBreak','Emph','Strong','Underline','Strikeout','Superscript','Subscript','SmallCaps','SingleQuoted','DoubleQuoted','Cite','Code','InlineMath','DisplayMath','RawInline','Link','Image','Note','Span','Plain','Para','LineBlock','CodeBlock','RawBlock','BlockQuote','OrderedList','BulletList','DefinitionList','Header','HorizontalRule','Table','Div','Figure'}
local function show(v)
  if type(v) == 'table' then
    local keys = {}
    for k in pairs(v) do keys[#keys + 1] = k end
    table.sort(keys, function(a, b) return tostring(a) < tostring(b) end)
    local parts = {}
    for _, k in ipairs(keys) do parts[#parts + 1] = tostring(k) .. '=' .. show(v[k]) end
    return '{' .. table.concat(parts, ',') .. '}'
  end
  return tostring(v)
end
for _, name in ipairs(names) do
  _G[name] = function(...)
    local args = table.pack(...)
    for i = 1, args.n do args[i] = show(args[i]) end
    return name .. '(' .. table.concat(args, ';', 1, args.n) .. ')'
  end
end
Blocksep = function() return '|' end
Doc = function(body, meta, vars) return 'Doc(' .. body .. ';' .. show(meta) .. ';' .. show(vars) .. ')' end
local doc = pandoc.read([[
---
title: The *title*
flag: true
list: [a, b]
---

# Head *x* {#h1 .c k=v}

A **b** ~~c~~ ^d^ ~e~ [f]{.smallcaps} [g]{.underline} 'h' "i" `j`{.lua} $k$ $$l$$ <b>
[m](u "t") ![n](i.png "it") o\
p
q[^1] [r]{#s} [@doe, p. 3]

[^1]: note

| a | b |
|:--|--:|
| 1 | 2 |

: cap

![fig](f.png){#fig}

::: {#d .c}
div
:::

3. one
4. two

- x

term
: def

> quote

```{.py #cb}
code
```

```{=html}
<div/>
```

---

| line
]], 'markdown')
return pandoc.write_classic(doc)
"###;

const ALL_ELEMENTS_ORACLE: &str = r###"Doc(Header(1;Str(Head)Space()Emph(Str(x));[("id","h1"),("class","c"),("k","v")])|Para(Str(A)Space()Strong(Str(b))Space()Strikeout(Str(c))Space()Superscript(Str(d))Space()Subscript(Str(e))Space()SmallCaps(Str(f))Space()Underline(Str(g))Space()SingleQuoted(Str(h))Space()DoubleQuoted(Str(i))Space()Code(j;[("id",""),("class","lua")])Space()InlineMath(k)Space()DisplayMath(l)Space()RawInline(html;<b>)SoftBreak()Link(Str(m);u;t;[("id",""),("class","")])Space()Image(Str(n);i.png;it;[("id",""),("class","")])Space()Str(o)LineBreak()Str(p)SoftBreak()Str(q)Note(Para(Str(note)))Space()Span(Str(r);[("id","s"),("class","")])Space()Cite(Str([@doe,)Space()Str(p.)Space()Str(3]);{1={citationHash=0,citationId=doe,citationMode=NormalCitation,citationNoteNum=2,citationPrefix=,citationSuffix=Str(,)Space()Str(p. 3)}}))|Table(Str(cap);{1=AlignLeft,2=AlignRight};{1=0.0,2=0.0};{1=Plain(Str(a)),2=Plain(Str(b))};{1={1=Plain(Str(1)),2=Plain(Str(2))}})|Figure(Plain(Str(fig));Plain(Image(Str(fig);f.png;;[("id",""),("class","")]));[("id","fig"),("class","")])|Div(Para(Str(div));[("id","d"),("class","c")])|OrderedList({1=Plain(Str(one)),2=Plain(Str(two))};3;Decimal;Period)|BulletList({1=Plain(Str(x))})|DefinitionList({1={Str(term)={1=Plain(Str(def))}}})|BlockQuote(Para(Str(quote)))|CodeBlock(code;[("id","cb"),("class","py")])|RawBlock(html;<div/>)|HorizontalRule()|LineBlock({1=Str(line)});{flag=true,list={1=Str(a),2=Str(b)},title=Str(The)Space()Emph(Str(title))};{})"###;

#[test]
fn write_classic_calls_the_global_function_of_each_element() {
    assert_eq!(full(ALL_ELEMENTS), ALL_ELEMENTS_ORACLE);
}

/// The order of the global reads and calls, through a metatable of `_G`.
const CALL_ORDER: &str = r###"local log = {}
setmetatable(_G, {__index = function(_, key)
  log[#log + 1] = 'get ' .. key
  return function() log[#log + 1] = 'call ' .. key return key end
end})
local doc = pandoc.Pandoc({pandoc.Para{pandoc.Emph{pandoc.Str 'x'}}, pandoc.Div{}}, {m = pandoc.MetaInlines{pandoc.Str 'y'}})
local result = pandoc.write_classic(doc)
setmetatable(_G, nil)
return result .. ' ' .. table.concat(log, ',')
"###;

const CALL_ORDER_ORACLE: &str = r###"Doc get Blocksep,call Blocksep,get Para,get Emph,get Str,call Str,call Emph,call Para,get Div,get Blocksep,call Blocksep,call Div,get Doc,get Str,call Str,call Doc"###;

#[test]
fn write_classic_reads_each_global_before_its_children() {
    assert_eq!(full(CALL_ORDER), CALL_ORDER_ORACLE);
}

#[test]
fn write_classic_gives_the_format_of_raw_text_in_lower_case() {
    let code = r#"
        function RawInline(format, text) return format .. '=' .. text end
        RawBlock, Para = RawInline, function(text) return text end
        Blocksep, Doc = function() return '|' end, function(body) return body end
        return pandoc.write_classic(pandoc.Pandoc {
          pandoc.Para { pandoc.RawInline('HTML', '<B>') }, pandoc.RawBlock('ΟΔΟΣ İ', 'X') })
    "#;
    assert_eq!(full(code), "html=<B>|οδοσ i\u{307}=X");
}

/// A missing callback, results that are not strings, and bad arguments.
const ERRORS: &str = r###"local out = {}
local function try(...)
  local ok, e = pcall(pandoc.write_classic, ...)
  out[#out + 1] = tostring(ok) .. ':' .. pandoc.utils.type(e) .. ':' .. tostring(e)
end
local doc = pandoc.Pandoc{pandoc.Para 'x'}
Blocksep = function() return '|' end
Doc = function(body) return body end
Str = function(s) return s end
Para = nil
try(doc)
Para = 7
try(doc)
Para = function() return nil end
try(doc)
Para = function() return {} end
try(doc)
Para = function() return true end
try(doc)
Para = function() return 42 end
try(doc)
Para = function() return 2.5 end
try(doc)
Para = function() error('boom', 0) end
try(doc)
Para = setmetatable({}, {__call = function(_, s) return '[' .. s .. ']' end})
try(doc)
Blocksep = nil
try(doc)
try('x')
try(doc, 'x')
try(doc, pandoc.Str 'x')
try()
return table.concat(out, '\n')
"###;

const ERRORS_ORACLE: &str = r###"false:PandocError:attempt to call a nil value
false:PandocError:attempt to call a number value
false:PandocError:string expected, got nil
false:PandocError:string expected, got table
false:PandocError:string expected, got boolean
true:string:42
true:string:2.5
false:PandocError:boom
true:string:[x]
false:PandocError:attempt to call a nil value
false:string:Pandoc expected, got string
	while retrieving Pandoc
	while retrieving function argument doc
	while retrieving arguments for function write_classic
false:string:WriterOptions userdata or table expected, got string
	while retrieving WriterOptions
	while retrieving function argument writer_options
	while retrieving arguments for function write_classic
false:string:WriterOptions expected, got Inline
	while retrieving WriterOptions
	while retrieving function argument writer_options
	while retrieving arguments for function write_classic
false:string:Pandoc expected, got no value
	while retrieving Pandoc
	while retrieving function argument doc
	while retrieving arguments for function write_classic"###;

#[test]
fn write_classic_reports_callback_and_argument_errors() {
    assert_eq!(full(ERRORS), ERRORS_ORACLE);
}

/// The variables of the writer options and a template.
const TEMPLATE: &str = r###"Blocksep = function() return '|' end
Str = function(s) return s end
Para = function(s) return 'P:' .. s end
Doc = function(body, meta, vars) return body .. '/' .. tostring(vars.x) .. '/' .. pandoc.utils.type(vars) .. '/' .. pandoc.utils.type(vars.x) end
local doc = pandoc.Pandoc({pandoc.Para 'p'}, {title = pandoc.MetaInlines{pandoc.Str 'T'}, x = 'meta'})
local plain = pandoc.write_classic(doc, {variables = {x = 'y'}})
Doc = function(body) return body .. '\n' end
local template = pandoc.template.compile('[$body$][$title$][$x$]')
local with_vars = pandoc.write_classic(doc, {template = template, variables = {x = 'var'}})
local with_meta = pandoc.write_classic(doc, pandoc.WriterOptions{template = template})
return plain .. '\n' .. with_vars .. '\n' .. with_meta
"###;

const TEMPLATE_ORACLE: &str = r###"P:p/y/pandoc Context/Doc
[P:p][T][var]
[P:p][T][meta]"###;

#[test]
fn write_classic_passes_the_variables_and_applies_the_template() {
    assert_eq!(full(TEMPLATE), TEMPLATE_ORACLE);
}

/// Documents with a `body` in the metadata, in the variables, or in both.
const BODY: &str = r###"Blocksep = function() return '\n' end
Str = function(s) return s end
Para = function(s) return 'P:' .. s end
Doc = function(body) return '[' .. body .. ']' end
local template = pandoc.template.compile '$for(body)$<$body$>$endfor$'
local function inlines(text) return pandoc.MetaInlines { pandoc.Str(text) } end
local lines = {}
local function add(name, meta, value)
  local doc = pandoc.Pandoc({ pandoc.Para 'p' }, { body = meta })
  local options = pandoc.WriterOptions { template = template, variables = { body = value } }
  lines[#lines + 1] = name .. ' ' .. pandoc.write_classic(doc, options):gsub('\n', '/')
end
add('none')
add('meta inlines', inlines 'm')
add('meta blocks', pandoc.MetaBlocks { pandoc.Para 'x', pandoc.Para 'y' })
add('meta list', pandoc.MetaList { inlines 'a', inlines 'b' })
add('meta map', { key = inlines 'v' })
add('meta true', true)
add('meta false', false)
add('meta empty list', pandoc.MetaList {})
for name, value in pairs({
  text = 'v', list = { 'a', 'b' }, map = { key = 'v' }, flag = true, empty = {}, number = 5,
  doc = pandoc.layout.literal 'd',
}) do
  add('variable ' .. name, nil, value)
  add('meta and variable ' .. name, inlines 'm', value)
end
table.sort(lines)
return table.concat(lines, '\n')"###;

const BODY_ORACLE: &str = r###"meta and variable doc <d><[P:p]>
meta and variable empty <true><[P:p]>
meta and variable flag <true><[P:p]>
meta and variable list <a><b><[P:p]>
meta and variable map <true><[P:p]>
meta and variable number <5><[P:p]>
meta and variable text <v><[P:p]>
meta blocks <P:x/P:y><[P:p]>
meta empty list <[P:p]>
meta false <false><[P:p]>
meta inlines <m><[P:p]>
meta list <a><b><[P:p]>
meta map <true><[P:p]>
meta true <true><[P:p]>
none <[P:p]>
variable doc <d><[P:p]>
variable empty <true><[P:p]>
variable flag <true><[P:p]>
variable list <a><b><[P:p]>
variable map <true><[P:p]>
variable number <5><[P:p]>
variable text <v><[P:p]>"###;

#[test]
fn write_classic_adds_the_result_of_doc_to_the_body_of_the_context() {
    assert_eq!(full(BODY), BODY_ORACLE);
}

/// Tables in the metadata and in the variables, with a classic writer (`w`)
/// and with `pandoc.scaffolding.Writer` (`s`).
const CONTEXT_TABLES: &str = r###"Blocksep = function() return '' end
Doc = function(body) return body end
pandoc.scaffolding.Writer.Pandoc = function() return '' end
local lines = {}
local function add(name, source, change, meta)
  local shown = {}
  for i, write in ipairs { pandoc.write_classic, pandoc.scaffolding.Writer } do
    local options = pandoc.WriterOptions { template = pandoc.template.compile(source) }
    if change then change(options) end
    shown[i] = write(pandoc.Pandoc({}, meta or {}), options)
  end
  lines[#lines + 1] = name .. ' w ' .. shown[1] .. ' s ' .. shown[2]
end
local both = '$m.k$|$if(e)$Y$else$N$endif$'
local x = '$for(x)$<$x$>$endfor$|$if(x)$Y$else$N$endif$'
add('assign_variables', both, function(o) o.variables = { m = { k = 'v' }, e = {} } end)
add('mutate_variables', both, function(o) o.variables.m = { k = 'v' } o.variables.e = {} end)
add('mutate_body_map', '$for(body)$<$body.k$>$endfor$|', function(o) o.variables.body = { k = 'v' } end)
add('mutate_x_map', x, function(o) o.variables.x = { k = 'v' } end)
add('empty variable', x, function(o) o.variables.x = {} end)
add('nested map', '$for(x.y)$<$x.y.k$>$endfor$', function(o) o.variables.x = { y = { k = 'v' } } end)
add('maps in a list', x, function(o) o.variables.x = { {}, { k = 'v' } } end)
add('empty meta list', x, nil, { x = pandoc.MetaList {} })
add('empty meta map', x, nil, { x = pandoc.MetaMap {} })
add('nested meta', x, nil, { x = pandoc.MetaList { pandoc.MetaList {}, pandoc.MetaMap {} } })
add('map over meta list', x, function(o) o.variables.x = { k = 'v' } end, { x = pandoc.MetaList {} })
add('meta list and other variable', x, function(o) o.variables.z = 'z' end, { x = pandoc.MetaList {} })
add('false over meta', x, function(o) o.variables.x = false end, { x = true })
return table.concat(lines, '\n')"###;

const CONTEXT_TABLES_ORACLE: &str = r###"assign_variables w v|Y s v|Y
mutate_variables w v|Y s v|Y
mutate_body_map w <v><>| s <v><>|
mutate_x_map w <true>|Y s <true>|Y
empty variable w <true>|Y s <true>|Y
nested map w <v> s <v>
maps in a list w <true><true>|Y s <true><true>|Y
empty meta list w |N s |N
empty meta map w <true>|Y s <true>|Y
nested meta w <><true>|Y s <><true>|Y
map over meta list w <true>|Y s <true>|Y
meta list and other variable w |N s |N
false over meta w <false>|N s <false>|N"###;

#[test]
fn a_writer_keeps_the_maps_of_the_variables_and_the_empty_lists_of_the_metadata() {
    assert_eq!(full(CONTEXT_TABLES), CONTEXT_TABLES_ORACLE);
}

#[test]
fn write_classic_works_in_restricted_mode() {
    let code = "Blocksep = function() return '|' end \
                Str = function(s) return s end \
                Para = function(s) return '<' .. s .. '>' end \
                Doc = function(body) return body end \
                return pandoc.write_classic(pandoc.Pandoc { pandoc.Para 'a', pandoc.Para 'b' })";
    assert_eq!(probe(Mode::Restricted, code), "<a>|<b>");
}

#[test]
fn documentation_describes_documented_functions_and_modules() {
    let code = r#"
        local D = pandoc.utils.documentation
        local out = {}
        for _, value in ipairs { pandoc.Str, pandoc.Pandoc, pandoc.utils, pandoc.utils.stringify,
                                 pandoc.write_classic, pandoc.cli.repl, pandoc, pandoc.layout.render,
                                 pandoc.read, pandoc.write, pandoc.system.read_file } do
          local text = D(value)
          out[#out + 1] = type(text) .. tostring(#text > 0)
        end
        out[#out + 1] = D(pandoc.Str, 'plain')
        local blocks = D(pandoc.utils, 'blocks')
        out[#out + 1] = pandoc.utils.type(blocks)
        out[#out + 1] = blocks[1].identifier .. ' ' .. pandoc.utils.stringify(blocks[1])
        out[#out + 1] = tostring(D(pandoc.Str) == D(pandoc.Str, 'ansi'))
        return table.concat(out, '\n')"#;
    let expected = "stringtrue\n".repeat(11)
        + "pandoc.Str\n\npandoc.Str(text)\n\nMakes a Str inline: one word of text.\n\n\
           Blocks\nmodule-pandoc.utils Module pandoc.utils\ntrue";
    assert_eq!(full(code), expected);
}

#[test]
fn documentation_rejects_other_values_as_pandoc_does() {
    let code = r#"
        local out = {}
        for _, value in ipairs { 123, 'x', {}, print, function() end, pandoc.List, pandoc.Str 'x' } do
          local ok, e = pcall(pandoc.utils.documentation, value)
          out[#out + 1] = tostring(ok) .. ':' .. pandoc.utils.type(e) .. ':' .. tostring(e)
        end
        local _, number = pcall(pandoc.utils.documentation, pandoc.Str, 1)
        out[#out + 1] = tostring(number)
        local _, unknown = pcall(pandoc.utils.documentation, pandoc.Str, 'nosuch')
        out[#out + 1] = tostring(unknown)
        return table.concat(out, '\n')"#;
    let expected = "false:PandocError:Undocumented object\n".repeat(7)
        + "string or table expected, got number\n\
           \twhile retrieving flavored format\n\
           \twhile retrieving function argument format\n\
           \twhile retrieving arguments for function documentation\n\
           Unknown output format 'nosuch'";
    assert_eq!(full(code), expected);
}

#[test]
fn documentation_has_a_text_for_each_name_of_pandoc() {
    // The oracle documents 210 names. Weavon has one function for
    // `pandoc.sha1` and `pandoc.utils.sha1`, and one for
    // `pandoc.types.Version` and `pandoc.utils.Version`, so the walk finds
    // each of them two times, as in Pandoc.
    let code = r#"
        local count, bad = 1, {}
        local function visit(prefix, value)
          for key, field in pairs(value) do
            if type(key) == 'string' and (type(field) == 'function' or type(field) == 'table') then
              local ok, text = pcall(pandoc.utils.documentation, field, 'plain')
              if ok then
                count = count + 1
                if #text == 0 then bad[#bad + 1] = prefix .. key end
              end
            end
          end
        end
        visit('pandoc.', pandoc)
        for _, name in ipairs { 'cli', 'format', 'image', 'json', 'layout', 'log', 'mediabag', 'path',
                                'scaffolding', 'structure', 'system', 'template', 'text', 'types',
                                'utils', 'zip' } do
          visit('pandoc.' .. name .. '.', pandoc[name])
        end
        return count .. ' ' .. table.concat(bad, ',')"#;
    assert_eq!(full(code), "210 ");
}

/// Runs the REPL with `input` as `io.stdin` and a `print` that collects
/// its lines. Returns the lines, then `=>` and the results of `pcall`.
const REPL: &str = r###"-- REPL harness: input on a temporary file as io.stdin, print captured.
local function repl(input, env)
  local file = io.tmpfile()
  file:write(input)
  file:seek('set')
  local saved_stdin, saved_print = io.stdin, print
  local out = {}
  io.stdin = file
  print = function(...)
    local t = table.pack(...)
    for i = 1, t.n do t[i] = tostring(t[i]) end
    out[#out + 1] = table.concat(t, '\t')
  end
  local results = table.pack(pcall(pandoc.cli.repl, env))
  io.stdin, print = saved_stdin, saved_print
  file:close()
  for i = 1, results.n do results[i] = tostring(results[i]) end
  return table.concat(out, '\n') .. '\n=> ' .. table.concat(results, ',', 1, results.n)
end
return repl
"###;

fn repl(input: &str, env: &str) -> String {
    full(&format!(
        "local repl = (function() {REPL} end)() return repl({input:?}, {env})"
    ))
}

#[test]
fn repl_returns_one_nil_when_it_runs_no_line() {
    assert_eq!(repl("", "nil"), "\n=> true,nil");
    assert_eq!(repl("\n6\n", "nil"), "\n=> true,nil");
    assert_eq!(repl("local x = 1\n", "nil"), "\n=> true");
}

#[test]
fn repl_evaluates_expressions_and_statements() {
    assert_eq!(
        repl(
            "1 + 2\nlocal x = 10\nx\nrepl_global = 5\nrepl_global\nreturn 7, 8\n",
            "nil"
        ),
        "3\nnil\n5\n7\t8\n=> true,7,8"
    );
}

#[test]
fn repl_stops_at_an_empty_line_and_aborts_a_statement_at_one() {
    assert_eq!(repl("6\n\n7\n", "nil"), "6\n=> true,6");
    assert_eq!(
        repl("6\nfor i=1,1 do\n\nend\n", "nil"),
        "6\nMultiline input aborted\nstdin:1: <eof> expected near 'end'\n=> true"
    );
    assert_eq!(
        repl("for i=1,2 do\nprint(i)\nend\nfor i=1,2 do\n", "nil"),
        "1\n2\nMultiline input aborted\n=> true"
    );
}

#[test]
fn repl_recovers_from_syntax_and_runtime_errors() {
    let output = repl(
        "1 +\n=5\nerror('boom')\nerror({})\nerror(nil)\nnil + 1\n42\n",
        "nil",
    );
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines[0], "stdin:1: unexpected symbol near '1'");
    assert_eq!(lines[1], "stdin:1: unexpected symbol near '='");
    assert_eq!(
        lines[2..7],
        [
            "stdin:1: boom",
            "stack traceback:",
            "\tstdin:1: in main chunk",
            "\t[C]: in ?",
            "\t[C]: in function 'pandoc.cli.repl'",
        ]
    );
    assert!(lines.iter().any(|line| {
        if let Some(rest) = line.strip_prefix("table: ") {
            let hex = rest.strip_prefix("0x").unwrap_or(rest);
            !hex.is_empty()
                && hex.chars().all(|c| c.is_ascii_hexdigit())
                && (cfg!(windows) || rest.starts_with("0x"))
        } else {
            false
        }
    }));
    assert!(lines.contains(&"nil"));
    let arithmetic = lines
        .iter()
        .position(|line| *line == "stdin:1: attempt to perform arithmetic on a nil value")
        .unwrap();
    assert_eq!(
        lines[arithmetic + 1..arithmetic + 4],
        [
            "stack traceback:",
            "\t[C]: in ?",
            "\t[C]: in function 'pandoc.cli.repl'"
        ]
    );
    assert!(!output.contains("[weavon]"));
    assert_eq!(lines[lines.len() - 2..], ["42", "=> true,42"]);
}

#[test]
fn repl_copies_the_globals_into_a_custom_environment() {
    let code = format!(
        "local repl = (function() {REPL} end)() \
         local env = {{ a = 1, print = 'mine' }} \
         local input = 'a\\nb = 2\\nreturn a, b, rawequal(pandoc, rawget(_ENV, \"pandoc\"))\\n' \
         local text = repl(input, env) \
         return text .. ' ' .. tostring(env.b) .. ' ' .. tostring(rawget(_G, 'b')) .. ' ' \
           .. tostring(env.pandoc == pandoc) .. ' ' .. type(env.print)"
    );
    assert_eq!(
        full(&code),
        "1\n1\t2\ttrue\n=> true,1,2,true 2 nil true function"
    );
}

#[test]
fn repl_rejects_an_environment_that_is_not_a_table() {
    assert_eq!(
        repl("", "'x'"),
        "\n=> false,table expected, got string\n\
         \twhile retrieving function argument env\n\
         \twhile retrieving arguments for function repl"
    );
}

#[test]
fn write_classic_calls_captioned_image_for_single_image_para() {
    let code = r#"
        local order = {}
        local handlers = {
          Blocksep = function() return '|' end,
          Str = function(s) return 'S(' .. s .. ')' end,
          Para = function(s) return 'Para(' .. s .. ')' end,
          Image = function(s, src, tit, attr) return 'Image(' .. s .. ',' .. src .. ',' .. tit .. ')' end,
          CaptionedImage = function(src, tit, cap, attr) return 'CapImg(' .. src .. ',' .. tit .. ',' .. cap .. ',' .. attr.id .. ')' end,
          Doc = function(b) return b end,
        }
        setmetatable(_G, {__index = function(_, k)
          order[#order + 1] = k
          return handlers[k]
        end})
        local doc = pandoc.Pandoc {
          pandoc.Para { pandoc.Image({ pandoc.Str 'alt' }, 'a.png', 'fig:t', pandoc.Attr('id1')) },
          pandoc.Para { pandoc.Image({}, 'b.png', '', pandoc.Attr('id2')) },
          pandoc.Para { pandoc.Image({ pandoc.Str 'c' }, 'c.png', 't'), pandoc.Str 'x' },
        }
        local out = pandoc.write_classic(doc)
        setmetatable(_G, nil)
        return out .. ' || ' .. table.concat(order, ',')
    "#;
    assert_eq!(
        full(code),
        "CapImg(a.png,fig:t,S(alt),id1)|CapImg(b.png,,,id2)|Para(Image(S(c),c.png,t)S(x)) || Blocksep,CaptionedImage,Str,CaptionedImage,Para,Image,Str,Str,Doc"
    );
}

#[test]
fn custom_script_detects_and_runs_classic_writer() {
    let source = r#"
        function Blocksep() return '\n' end
        function Str(s) return s:upper() end
        function Space() return '_' end
        function Para(s) return '[' .. s .. ']' end
        function CaptionedImage(src, tit, cap, attr) return 'IMG:' .. src .. ':' .. cap .. ':' .. attr.id end
        function Doc(body, meta, vars) return body .. '|' .. tostring(vars.k) end
    "#;
    let script = LuaFilter {
        path: "classic.lua",
        source: source.as_bytes(),
    };
    let mut env = environment();
    let mut ctx = Context::pure();
    let mut custom = crate::CustomScript::load(&script, env.clone(), &mut ctx).unwrap();
    let kind = custom.writer_kind().unwrap();
    assert_eq!(kind, crate::ScriptKind::Text);
    let doc = Pandoc {
        meta: Default::default(),
        blocks: vec![
            weavon_ast::Block::Para(vec![
                weavon_ast::Inline::Str("hi".into()),
                weavon_ast::Inline::Space,
                weavon_ast::Inline::Str("all".into()),
            ]),
            weavon_ast::Block::Para(vec![weavon_ast::Inline::image(
                weavon_ast::Attr::new("p1", vec![], vec![]),
                vec![weavon_ast::Inline::Str("cap".into())],
                weavon_ast::Target {
                    url: "p.png".into(),
                    title: "fig:t".into(),
                },
            )]),
        ],
    };
    env.writer_options.variables.insert(
        "k",
        weavon_templates::Val::from(weavon_layout::literal("v")),
    );
    let output = custom
        .write(kind, &doc, &env.writer_options, &[], &mut ctx)
        .unwrap();
    assert_eq!(
        output,
        weavon_core::Output::Text("[HI_ALL]\nIMG:p.png:CAP:p1|v".into())
    );

    // A non-function `Doc` does not make a classic custom writer.
    let bad = LuaFilter {
        path: "bad.lua",
        source: b"Doc = 42\n",
    };
    let bad_custom = crate::CustomScript::load(&bad, env, &mut ctx).unwrap();
    let err = bad_custom.writer_kind().unwrap_err();
    assert_eq!(err.exit_code(), 4);
    assert_eq!(err.to_string(), "bad.lua does not contain a custom writer");
}

#[test]
fn the_banner_waits_for_the_end_of_the_state_off_a_terminal() {
    let lua = Lua::new();
    banner(&lua, false);
    banner(&lua, false);
    let mut deferred = lua.remove_app_data::<DeferredStdout>().unwrap();
    assert_eq!(deferred.0, banner_text().repeat(2).into_bytes());
    // The test writes nothing to standard output.
    deferred.0.clear();
}
