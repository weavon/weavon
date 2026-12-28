# Third-party notices for `weavon-lua`

This crate contains material from the projects below. Each one keeps its own
licence. The rest of the crate has the licence `MIT OR Apache-2.0`.

- `lua-5.4.8/`: the 59 source files of Lua 5.4.8, unchanged (MIT).
  `build.rs` compiles a changed copy of some of the C files. The changes
  are in the section "Changes to Lua 5.4.8".
- `lpeg-1.1.0/`: the 13 C files and `re.lua` of LPeg 1.1.0, unchanged (MIT,
  ADR 19). `build.rs` compiles a changed copy of the C files. The changes
  are in the section "Changes to LPeg 1.1.0".
- The document types in Lua (`src/peek.rs`, `src/push.rs`,
  `src/properties.rs`, `src/construct.rs`, `src/object.rs`, `src/show.rs`,
  `src/prelude.lua`): a port of `pandoc-lua-marshal` 0.3.2.1,
  `hslua-objectorientation` 2.5.0, `hslua-marshalling` 2.3.2,
  `hslua-core` 2.3.2.1 and `hslua-list` 1.1.4 (MIT). The files `Walk.hs`,
  `SpliceList.hs` and `Topdown.hs` of `pandoc-lua-marshal` are GPL and are
  not used (ADR 16 in `docs/ADR.md`).
- The merge of two inline lists (`append` in `src/utils.rs`) and the table
  normalization (`src/normalize.rs`): ports of `Text.Pandoc.Builder` of
  `pandoc-types` 1.23.1 (BSD-3-Clause). The order of the nodes in the tree
  walk (`src/walk.rs`) comes from the oracle matrix, not from
  `pandoc-types`.

- `pandoc.path` (`src/path.rs` and `src/path/rules.rs`): a port of
  `hslua-module-path` 1.2.0 (MIT) and of the POSIX and Windows rules of
  `System.FilePath` in `filepath` 1.5.4.0 (BSD-3-Clause). `pandoc.text`
  (`src/text.rs`): a port of `hslua-module-text` 1.2.0 (MIT).

- `pandoc.system` (`src/system.rs`, `src/os.rs`): the argument names and
  rules, the names of the functions in argument errors, the name rule of
  `xdg`, and the steps of `with_environment` follow `HsLua.Module.System`
  of `hslua-module-system` 1.3.0 (MIT).

## Changes to LPeg 1.1.0

`build/lpeg.rs` writes a copy of each LPeg file to the build folder and changes
the copy. The files in `lpeg-1.1.0/` stay unchanged.

- `lpvm.c`, `lpcap.c` and `lptree.c` check the limits of the state in
  their loops. The capture walks of `findopen`, `nextcap`, `findback` and
  `substcap` charge their steps when they end, and `stringcap` charges the
  length of its format (`lpcap.c`). `newtree` charges the size of each new
  tree, and `correctassociativity` charges each node that it moves
  (`lptree.c`). `runtimecap` removes the old values of a match-time
  capture with one rotation (`lpcap.c`).
- A match owns its capture list, its backtrack stack, its subject, its code
  and its table of values through a record in the C frame of `lp_match`. No
  slot of the Lua stack and no entry of the registry holds the record. The
  match runs in a protected call, so the two arrays are free after a result
  and after an error (`lptree.c`, `lpvm.c`, `lpcap.c`, `src/weavon_state.c`).
- `stringcap` reads its format again after each nested capture, because the
  capture can run a script (`lpcap.c`).
- `pushnestedvalues` and `numcap` check the Lua stack before they push a
  value after the values of nested captures (`lpcap.c`).
- The garbage collector owns the compiled code of a pattern. The code is a
  userdata in user value 2 of the pattern, and it starts with a tag that only
  `lpcode.c` sets (`lpcode.c`, `lptree.c`). `Pattern` has no field `code`
  (`lptree.h`). `freecode` and `lp_gc` are removed, so a pattern has no
  `__gc` metamethod.
- `lp_match` and `lp_printcode` read the code on each call and check its
  tag. `lp_match` also refuses a pattern whose `ktable` is not a table
  (`lptree.c`).
- A new pattern shares one empty table as its `ktable`, in place of the
  pattern metatable (`lptree.c`).
- `newtree` refuses a tree with more nodes than `MAXTREESIZE` with the Lua
  error "pattern too large". Each caller computes the number of nodes as a
  `lua_Integer`, so the number cannot wrap before the check (`lptree.c`).
  The size of a code block is a `lua_Integer` before its check, and
  `fixedlen` gives `INT_MAX` for a length that does not fit in an `int`
  (`lpcode.c`).
- Each recursive walk of a pattern tree stops with the Lua error "pattern
  nesting too deep" when the C stack of its thread has less than
  `WEAVON_LPEG_RESERVE` bytes left. On a thread that gives no limits of its
  stack, the walk stops at a depth of `WEAVON_LPEG_MAXDEPTH`
  (`weavon_lpeg.h`). The walks are `finalfix`, `correctkeys`, `verifyrule`
  and `checkloops` (`lptree.c`), and `hascaptures`, `checkaux`, `fixedlen`,
  `getfirst`, `headfail`, `codegen` and `codegrammar` (`lpcode.c`). Each
  walker also charges its work to the limits of the state. A walk with no
  state stops, and the function of `lptree.c` that began the walk raises
  the error. A walk with a state runs in a protected call in which no
  finalizer runs, and its error comes again from the frame of the function
  that began the walk.
- `getfirst` adds no byte above `UCHAR_MAX` to the first set of an
  `lpeg.utfR` range. For a negative code point, `codeutftree` can store such
  a first byte (`lpcode.c`). `utf_to` multiplies this byte, because C does
  not define the left shift of a negative number (`lpvm.h`).
- The captures of a match also stop with the Lua error "subcapture nesting
  too deep" when the C stack of the thread has less than
  `WEAVON_LPEG_RESERVE` bytes left (`lpcap.c`). String and substitution
  captures do this check at each level of nesting. The check compares the
  frame of the capture with the field `stacklow` of `CapState`, the lowest
  address of the C stack, which the walk of the captures reads when it starts
  (`lpcap.h`, `lpcap.c`, `lpvm.c`).

## Changes to Lua 5.4.8

`build.rs` writes a copy of each changed Lua file to the build folder and
changes the copy. The files in `lua-5.4.8/` stay unchanged. The comments of
`build.rs` give each change.

- The long loops of `lstrlib.c`, `ltablib.c`, `lutf8lib.c`, `lbaselib.c`
  and `loslib.c` check the limits of the state.
- The work inside one instruction counts against the instruction limit.
  This is the compare, the hash and the copy of a long string (`lstring.c`,
  `lvm.c`), the conversion of a string to a number (`lobject.c`), a move
  of many values (`ldo.c`, `ltm.c`, `lapi.c`, `lvm.c`) and the parse of a
  chunk (`lzio.c`, `llex.c`). `ldebug.c` charges this work between two
  instructions (`src/weavon_debt.c`).
- `pcall`, `xpcall`, the functions of `coroutine`, a message handler, a
  `__close` metamethod and `load` cannot catch a stop at a limit
  (`lbaselib.c`, `lcorolib.c`, `ldebug.c`, `lfunc.c`).
- A large growth of the Lua stack and a stack overflow count against the
  instruction limit. A C call of Lua stops when the C stack of its thread
  is short (`ldo.c`, `lstate.c`).
- Restricted and sandboxed mode give no table a finalizer of a script
  (`lgc.c`, `src/weavon_finalizer.c`).
- The instructions of a finalizer count against the limits of the state,
  although Lua calls no hook there (`ldebug.c`). After a limit stops a
  finalizer, the next instruction of its thread gives the stop again
  (`lgc.c`).
- The functions of `src/debug_guard.c` take the place of each function of
  `debug` except `traceback` (`ldblib.c`).
- `global_State` has fields for the limits of the state, for the hook that
  counts instructions and for the running matches of LPeg. The collector
  marks the values of these matches, and `lua_close` releases the limits
  (`lstate.h`, `lstate.c`, `lgc.c`, `src/weavon_state.c`). The hook that
  counts instructions goes to each thread of the state (`ldblib.c`,
  `src/debug_guard.c`).
- The pool of `src/pool.rs` closes each file that a script opened
  (`liolib.c`). A change of the locale marks the state, so the pool does
  not use it again (`loslib.c`).

## Lua 5.4.8

```text
Lua 5.4.8 (https://www.lua.org/ftp/lua-5.4.8.tar.gz). The notice at the end
of `src/lua.h`:

Copyright (C) 1994-2025 Lua.org, PUC-Rio.

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## LPeg 1.1.0

```text
LPeg 1.1.0 (https://www.inf.puc-rio.br/~roberto/lpeg/lpeg-1.1.0.tar.gz,
SHA-256 4b155d67d2246c1ffa7ad7bc466c1ea899bbc40fef0257cc9c03cecbaed4352a).
The release has no licence file. Each source file says "see 'lpeg.html' for
license". The text below is the section "License" of `lpeg.html`.

Copyright (c) 2007-2023 Lua.org, PUC-Rio.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to
deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or
sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## `pandoc-lua-marshal` and `hslua`

```text
pandoc-lua-marshal 0.3.2.1
(https://hackage.haskell.org/package/pandoc-lua-marshal-0.3.2.1), file LICENSE:

MIT License

Copyright (c) 2021-2026 Albert Krewinkel

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

hslua-objectorientation 2.5.0, hslua-marshalling 2.3.2 and hslua-core 2.3.2.1
(https://hackage.haskell.org/package/hslua-objectorientation-2.5.0), file LICENSE:

Copyright © 1994-2023 Lua.org, PUC-Rio.
Copyright © 2007-2012 Gracjan Polak
Copyright © 2012-2015 Ömer Sinan Ağacan
Copyright © 2016-2026 Albert Krewinkel

Permission is hereby granted, free of charge, to any person obtaining a
copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be included
in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

hslua-list 1.1.4 (https://hackage.haskell.org/package/hslua-list-1.1.4), file LICENSE:

Copyright © 2021-2024 Albert Krewinkel

Permission is hereby granted, free of charge, to any person obtaining a
copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be included
in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## `pandoc-types` 1.23.1

```text
Copyright (c) 2006-2023, John MacFarlane

All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

    * Redistributions of source code must retain the above copyright
      notice, this list of conditions and the following disclaimer.

    * Redistributions in binary form must reproduce the above
      copyright notice, this list of conditions and the following
      disclaimer in the documentation and/or other materials provided
      with the distribution.

    * Neither the name of John MacFarlane nor the names of other
      contributors may be used to endorse or promote products derived
      from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## `hslua-module-path` 1.2.0

```text
MIT License

Copyright © 2020-2026 Albert Krewinkel

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## `hslua-module-text` 1.2.0

```text
Copyright (c) 2017-2026 Albert Krewinkel

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be included
in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## `hslua-module-system` 1.3.0

```text
Copyright (c) 2019-2026 Albert Krewinkel

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be included
in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## `filepath` 1.5.4.0

```text
Copyright Neil Mitchell 2005-2020.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

    * Redistributions of source code must retain the above copyright
      notice, this list of conditions and the following disclaimer.

    * Redistributions in binary form must reproduce the above
      copyright notice, this list of conditions and the following
      disclaimer in the documentation and/or other materials provided
      with the distribution.

    * Neither the name of Neil Mitchell nor the names of other
      contributors may be used to endorse or promote products derived
      from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
