#!/usr/bin/env python3
"""Writes and records the oracle matrix of the script entrances: custom
readers (`pandoc -f s.lua`), custom writers (`pandoc -t s.lua`) and the
interpreter (`pandoc lua s.lua`).

Usage (from the root of the worktree, with `WEAVON_ORACLE_PANDOC` set and `GHCRTS` set to `-M3g`):

    python3 -I crates/weavon-lua/tools/script-matrix.py

The tool writes `crates/weavon-lua/tests/replay/scripts.txt` and runs each
case with Pandoc 3.14 (`$WEAVON_ORACLE_PANDOC`) in a temporary folder, one
process at a time with a limit of 60 s. It writes the exit code and the
output to `scripts-expected.txt`: the standard output for the exit code 0
and the standard error for each other code. An interpreter case writes its
result to the file that its first argument names, and the record holds
that file in place of the standard output.

The format of `scripts.txt`: a line `@@@ case NAME KIND ARG...` starts a
case (KIND is `reader`, `writer` or `lua`), a line `--- script` starts the
Lua file `s.lua`, a line `--- input` starts the input file `in.txt` (a
document in the native form for a writer). The commands:

    reader: pandoc -f s.lua -t json in.txt
    writer: pandoc -f native -t s.lua in.txt
    lua:    pandoc lua s.lua out.txt ARG...
"""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools"))
from oracle import checked_oracle  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
REPLAY = os.path.join(HERE, "..", "tests", "replay")
HEADER = "@@@ "

SHOW_SOURCES = """function Reader(input, opts)
  local parts = {}
  for _, s in ipairs(input) do parts[#parts + 1] = s.name .. '=' .. s.text end
  return pandoc.Pandoc({pandoc.Para(tostring(input)), pandoc.Para(table.concat(parts, '|')),
    pandoc.Para(table.concat({tostring(opts.columns), tostring(FORMAT), #input, type(input),
      pandoc.utils.type(input), tostring(PANDOC_SCRIPT_FILE), pandoc.utils.type(opts)}, ' '))})
end
"""

DOC = '[Header 1 ("h",[],[]) [Str "Head"],Para [Emph [Str "a"],Space,Str "b"],BulletList [[Plain [Str "c"]]]]\n'

SCAFFOLD = """local W, L = pandoc.scaffolding.Writer, pandoc.layout
W.Inline.Str = function(s) return s.text end
W.Inline.Space = L.space
W.Inline.Emph = function(e) return {'_', W.Inlines(e.content), '_'} end
W.Block.Header = function(h) return {('#'):rep(h.level), ' ', W.Inlines(h.content)} end
W.Block.Plain = function(p) return W.Inlines(p.content) end
W.Block.Para = W.Block.Plain
W.Block.BulletList = function(list)
  local items = {}
  for i, item in ipairs(list.content) do items[i] = L.hang(W.Blocks(item, L.cr), 2, '- ') end
  return L.concat(items, L.cr)
end
"""

SHOW_ERRORS = """local function try(label, f, ...)
  print(label, (tostring(select(2, pcall(f, ...))):gsub('0x%x+', 'ADDRESS')))
end
"""


def nested(depth):
    return (
        SCAFFOLD
        + f"""Writer = function(_, opts)
  local inline = pandoc.Str 'x'
  for _ = 1, {depth} do inline = pandoc.Emph {{inline}} end
  local block = pandoc.Plain {{inline}}
  for _ = 1, {depth} do block = pandoc.BulletList {{{{block}}}} end
  return W(pandoc.Pandoc {{pandoc.Para {{inline}}, block}}, opts)
end
"""
    )


CASES = [
    ("reader-sources", "reader", [], SHOW_SOURCES, "one\ntwo\n"),
    ("reader-markdown", "reader", [], "function Reader(input) return pandoc.read(tostring(input), 'markdown') end\n",
     "# Title\n\n*a* and \"b\"\n"),
    ("reader-bytes", "reader", [],
     "function ByteStringReader(input, opts) return pandoc.Pandoc{pandoc.Para(type(input) .. ' ' .. #input .. ' ' .. pandoc.utils.type(opts))} end\n",
     "one\ntwo\n"),
    ("reader-both", "reader", [],
     "function Reader() return pandoc.Pandoc{pandoc.Para'text'} end\nfunction ByteStringReader() return pandoc.Pandoc{pandoc.Para'bytes'} end\n",
     "x\n"),
    ("reader-none", "reader", [], "x = 1\n", "x\n"),
    ("reader-reader-table", "reader", [], "Reader = {}\n", "x\n"),
    ("reader-error", "reader", [], "function Reader() error('boom') end\n", "x\n"),
    ("reader-number", "reader", [], "function Reader() return 5 end\n", "x\n"),
    ("reader-blocks", "reader", [], "function Reader() return pandoc.Blocks{pandoc.Para'x'} end\n", "x\n"),
    ("reader-nil", "reader", [], "function Reader() end\n", "x\n"),
    ("reader-syntax", "reader", [], "function Reader(\n", "x\n"),
    ("reader-load-error", "reader", [], "error('at load')\n", "x\n"),
    ("reader-globals", "reader", [],
     "function Reader() return pandoc.Pandoc{pandoc.Para(table.concat({type(PANDOC_READER_OPTIONS), type(PANDOC_WRITER_OPTIONS), type(PANDOC_STATE), tostring(FORMAT), type(pandoc.read)}, ' '))} end\n",
     "x\n"),
    ("writer-basic", "writer", [],
     "function Writer(doc, opts) return 'w:' .. #doc.blocks .. ' ' .. tostring(FORMAT) .. ' ' .. pandoc.utils.type(opts) .. ' ' .. pandoc.utils.stringify(doc) end\n",
     DOC),
    ("writer-newline", "writer", [], "function Writer() return 'a\\n' end\n", DOC),
    ("writer-two-newlines", "writer", [], "function Writer() return 'a\\n\\n' end\n", DOC),
    ("writer-empty", "writer", [], "function Writer() return '' end\n", DOC),
    ("writer-number", "writer", [], "function Writer() return 12 end\n", DOC),
    ("writer-bytes", "writer", [], "function ByteStringWriter(doc) return 'b' .. #doc.blocks .. '\\n' end\n", DOC),
    ("writer-both", "writer", [],
     "function Writer() return 'text' end\nfunction ByteStringWriter() return 'bytes' end\n", DOC),
    ("writer-pandoc-write", "writer", [],
     "function Writer(doc, opts) return pandoc.write(doc:walk{Str = function(s) return pandoc.Str(s.text:upper()) end}, 'html', opts) end\n",
     DOC),
    ("writer-none", "writer", [], "x = 1\n", DOC),
    ("writer-error", "writer", [], "function Writer() error('bad') end\n", DOC),
    ("writer-table", "writer", [], "function Writer() return {} end\n", DOC),
    ("writer-nil", "writer", [], "function Writer() end\n", DOC),
    ("writer-syntax", "writer", [], "function Writer(\n", DOC),
    ("writer-globals", "writer", [],
     "function Writer() return table.concat({type(PANDOC_READER_OPTIONS), type(PANDOC_WRITER_OPTIONS), tostring(PANDOC_DOCUMENT), type(PANDOC_STATE), tostring(FORMAT)}, ' ') end\n",
     DOC),
    ("writer-classic", "writer", [],
     "Para = function(text) return '[' .. text .. ']' end\nStr = function(text) return text:upper() end\n"
     "Space = function() return '_' end\nBlocksep = function() return '\\n' end\nDoc = function(body) return body end\n",
     '[Para [Str "a",Space,Str "b"]]\n'),
    ("scaffold-elements", "writer", [], SCAFFOLD + "Writer = W\n", DOC),
    ("scaffold-options", "writer", [],
     SCAFFOLD + "W.Inline.Str = function(s, opts) return s.text .. opts.columns end\n"
     "W.Block.Para = function(p, ...) return {W.Inlines(p.content), select('#', ...) .. type(...)} end\n"
     "Writer = function(doc) return W(doc, pandoc.WriterOptions {columns = 9}) end\n",
     '[Para [Str "one",Space,Str "two",Space,Str "three"]]\n'),
    ("scaffold-separators", "writer", [],
     SCAFFOLD + "W.Block.Div = function(d) return {'[', W.Blocks(d.content, ';'), ']', W.Blocks(d.content), '.'} end\n"
     "Writer = W\n",
     '[Div ("",[],[]) [Para [Str "a"],Para [Str "b"]],Para [Str "c"]]\n'),
    ("scaffold-values", "writer", [],
     SCAFFOLD + "W.Inline.Str = setmetatable({}, {__call = function(_, s) return pandoc.List {s.text, 5, '!'} end})\n"
     "W.Inline.Space = '~'\nW.Block.Para = function(p) return W.Inlines(p.content), 'ignored' end\n"
     "function Writer(doc, opts)\n  local text = W(doc, opts)\n"
     "  return type(text) .. text .. L.render(W.Inline(pandoc.Str 'direct')) .. L.render(W.Blocks(doc.blocks, '|'))\nend\n",
     '[Para [Str "a",Space,Str "b"],Para [Str "c"]]\n'),
    ("scaffold-overrides", "writer", [],
     SCAFFOLD + "local blocks = W.Blocks\nW.Blocks = function(list, sep) return L.concat {'<', blocks(list, sep), '>'} end\n"
     "W.Inlines = function(list) return #list .. '' end\n"
     "W.Pandoc = function(doc, opts) return {'P', type(opts), W.Blocks(doc.blocks)} end\nWriter = W\n", DOC),
    ("scaffold-template", "writer", [],
     SCAFFOLD + "function Writer(doc, opts)\n  doc.meta.title = pandoc.Inlines '*t*'\n"
     "  doc.meta.list = {pandoc.Inlines 'x', pandoc.Blocks {pandoc.Para 'y', pandoc.Para 'z'}}\n  doc.meta.v = 'meta'\n"
     "  opts.variables = {v = 'variable'}\n"
     "  opts.template = pandoc.template.compile '$title$ $for(list)$($list$)$sep$,$endfor$ $v$\\n  $body$\\nend'\n"
     "  return W(doc, opts)\nend\n", DOC),
    ("scaffold-template-context", "writer", [],
     SCAFFOLD + "W.Pandoc = function(doc) return W.Blocks(doc.blocks), {body = 'own', extra = L.literal 'e'} end\n"
     "function Writer(doc, opts)\n  opts.template = pandoc.template.compile '$for(body)$[$body$]$endfor$ $extra$'\n"
     "  return W(doc, opts)\nend\n", DOC),
    ("scaffold-missing-block", "writer", [], "Writer = pandoc.scaffolding.Writer\n", DOC),
    ("scaffold-missing-inline", "writer", [],
     "Writer = pandoc.scaffolding.Writer\nWriter.Block.Header = function(h) return Writer.Inlines(h.content) end\n", DOC),
    ("scaffold-error", "writer", [],
     SCAFFOLD + "W.Inline.Str = function(s) error('no ' .. s.text) end\nWriter = W\n", DOC),
    ("scaffold-error-wrapped", "writer", [],
     SCAFFOLD + "W.Inline.Str = function(s) return s.none.text end\n"
     "local function wrapped(doc, opts) local text = W(doc, opts) return text end\n"
     "function Writer(doc, opts) local text = wrapped(doc, opts) return text end\n", DOC),
    ("scaffold-bad-result", "writer", [],
     SCAFFOLD + "W.Inline.Str = function() return {'a', {}} end\nWriter = W\n", DOC),
    ("scaffold-yield", "writer", [],
     SCAFFOLD + "W.Inline.Str = function() coroutine.yield() end\n"
     "function Writer(doc, opts) return tostring(select(2, coroutine.wrap(pcall)(W, doc, opts))) end\n", DOC),
    ("scaffold-nested", "writer", [], nested(40), DOC),
    ("writer-deep-error", "writer", [],
     "local function deep(n) if n == 0 then error('bottom') end return (deep(n - 1)) end\n"
     "function Writer() return deep(40) end\n", DOC),
    ("writer-template", "writer", [],
     "local L, T = pandoc.layout, pandoc.template\n"
     "function Writer()\n  local template = T.compile '[$a$]\\n  $b$\\n$for(c)$$c$$sep$;$endfor$\\n$m.x$$m.y$'\n"
     "  local long = L.concat({'one', 'two', 'three', 'four'}, L.space)\n"
     "  local doc = T.apply(template, {a = long, b = L.cblock('x', 5) .. L.cr .. 'y', c = {long, 2, true, 'z'}, m = {x = 1.5, y = {}}})\n"
     "  return table.concat({pandoc.utils.type(doc), L.offset(doc), L.height(doc), L.render(doc, 10), L.render(doc)}, '\\n')\nend\n", DOC),
    ("writer-template-errors", "writer", [],
     SHOW_ERRORS.replace("print(", "out[#out + 1] = table.concat({").replace("')))\n", "'))}, ' ')\n")
     + "out = {}\nlocal T = pandoc.template\nlocal template = T.compile '$a$'\n"
     "function Writer()\n  try('value', T.apply, template, {a = print})\n  try('nested', T.apply, template, {a = {b = {print}}})\n"
     "  try('context', T.apply, template, 5)\n  try('template', T.apply, 5, {})\n"
     "  try('callback', T.meta_to_context, {a = pandoc.Inlines 'x'}, print, function() return {{}} end)\n"
     "  return table.concat(out, '\\n')\nend\n", DOC),
    ("writer-argument-errors", "writer", [],
     SHOW_ERRORS.replace("print(", "out[#out + 1] = table.concat({").replace("')))\n", "'))}, ' ')\n")
     + "out = {}\nlocal types = {pandoc.utils.Version, pandoc.types.Version, pandoc.WriterOptions, pandoc.ReaderOptions, pandoc.Str, pandoc.Cell}\n"
     "local values = {io.stdout, lpeg.P 'a', pandoc.Space(), true, print}\n"
     "function Writer()\n  for i, f in ipairs(types) do for j, v in ipairs(values) do try(i .. ' ' .. j, f, v) end end\n"
     "  return table.concat(out, '\\n')\nend\n", DOC),
    ("lua-arguments", "lua", ["b", "c-d"],
     "local out = {}\nfor i = -1, #arg do out[#out + 1] = i .. '=' .. (i == 1 and 'OUT' or tostring(arg[i])) end\n"
     "local rest = table.pack(...)\nout[#out + 1] = rest.n .. ' ' .. tostring(rest[2]) .. ' ' .. tostring(rest[3])\n"
     "local f = io.open(arg[1], 'w') f:write(table.concat(out, '\\n'), '\\n') f:close()\n",
     ""),
    ("lua-globals", "lua", [],
     "local f = io.open(arg[1], 'w')\n"
     "f:write(table.concat({tostring(PANDOC_SCRIPT_FILE), tostring(FORMAT), type(PANDOC_STATE), tostring(PANDOC_READER_OPTIONS), tostring(PANDOC_WRITER_OPTIONS), type(pandoc.read), type(pandoc.write), type(lpeg), pandoc.write(pandoc.read('*a*'), 'html')}, ' '), '\\n') f:close()\n",
     ""),
    ("lua-error", "lua", [], "error('x')\n", ""),
    ("lua-error-in-function", "lua", [], "local function f() error('deep') end\nf()\n", ""),
    ("lua-syntax", "lua", [], "x = = 1\n", ""),
    ("lua-return", "lua", [], "local f = io.open(arg[1], 'w') f:write('ran\\n') f:close()\nreturn 1, 2\n", ""),
]


def command(pandoc, kind, args):
    if kind == "reader":
        return [pandoc, "-f", "s.lua", "-t", "json", "in.txt"]
    if kind == "writer":
        return [pandoc, "-f", "native", "-t", "s.lua", "in.txt"]
    return [pandoc, "lua", "s.lua", "out.txt"] + args


def record(pandoc, case):
    name, kind, args, script, text = case
    with tempfile.TemporaryDirectory(prefix="lua-scripts-") as folder:
        with open(os.path.join(folder, "s.lua"), "w", encoding="utf-8") as handle:
            handle.write(script)
        with open(os.path.join(folder, "in.txt"), "w", encoding="utf-8") as handle:
            handle.write(text)
        try:
            done = subprocess.run(command(pandoc, kind, args), cwd=folder, capture_output=True, timeout=60)
        except subprocess.TimeoutExpired:
            sys.exit(f"the oracle did not end in 60 s: {name}")
        if done.returncode == 251 and b"Heap exhausted" in done.stderr:
            sys.exit(f"the oracle reached its heap limit: {name}")
        output = done.stdout if done.returncode == 0 else done.stderr
        if kind == "lua" and done.returncode == 0:
            with open(os.path.join(folder, "out.txt"), "rb") as handle:
                output = handle.read()
    text = output.decode("utf-8")
    if not text.endswith("\n"):
        sys.exit(f"output with no final newline: {name}")
    if any(line.startswith(HEADER) for line in text.split("\n")):
        sys.exit(f"output with a header line: {name}")
    return f"{HEADER}{name} {done.returncode}\n{text}"


def main():
    pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    if not pandoc or "GHCRTS" not in os.environ:
        sys.exit("set WEAVON_ORACLE_PANDOC and GHCRTS first")
    checked_oracle(pandoc)
    parts = [
        "# The oracle matrix of the script entrances.\n",
        "# `tools/script-matrix.py` writes this file. Do not edit it.\n",
    ]
    for name, kind, args, script, text in CASES:
        if "\n--- " in "\n" + script or "\n--- " in "\n" + text:
            sys.exit(f"a part with a marker line: {name}")
        parts.append(f"{HEADER}case {name} {kind} {' '.join(args)}".rstrip() + "\n")
        parts.append(f"--- script\n{script}--- input\n{text}")
    with open(os.path.join(REPLAY, "scripts.txt"), "w", encoding="utf-8") as handle:
        handle.write("".join(parts))
    results = [record(pandoc, case) for case in CASES]
    with open(os.path.join(REPLAY, "scripts-expected.txt"), "w", encoding="utf-8") as handle:
        handle.write("".join(results))
    failures = sum(1 for result in results if not result.split("\n", 1)[0].endswith(" 0"))
    print(f"{len(CASES)} cases, {failures} with an error exit")


if __name__ == "__main__":
    main()
