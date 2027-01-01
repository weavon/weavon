//! The libraries `lpeg` and `re` of LPeg 1.1.0 (ADR 19).
//!
//! Pandoc gives both modules to each Lua state: as the globals `lpeg` and
//! `re`, in `package.loaded`, and through a fifth entry of
//! `package.searchers` that finds them again after a script removes them
//! from `package.loaded`. LPeg has no file, network or process access, so
//! restricted mode gets the two globals too. `build.rs` instruments the
//! LPeg VM and capture loops in `$OUT_DIR` to poll deadlines, cancellation
//! tokens, and the instruction budget, while the memory limit counts the
//! arrays of a match, which come from the allocator of the state.

use mlua::{Function, Lua, Table, Value};

use crate::peek::Peek;
use crate::push;
use crate::runtime::Mode;

#[allow(unsafe_code, reason = "declares `luaopen_lpeg` of the C library LPeg")]
mod ffi {
    unsafe extern "C-unwind" {
        /// The entry function of LPeg in `lptree.c`.
        pub(super) fn luaopen_lpeg(state: *mut mlua::ffi::lua_State) -> std::ffi::c_int;
    }
}

/// Returns `luaopen_lpeg` as a Lua function.
#[allow(
    unsafe_code,
    reason = "makes a Lua function from `luaopen_lpeg` with `create_c_function`"
)]
fn lpeg_opener(lua: &Lua) -> Peek<Function> {
    // SAFETY: `create_c_function` is `unsafe` because Lua runs the C
    // function without a check. The argument for `luaopen_lpeg` has four
    // parts.
    // 1. The function is `luaopen_lpeg` of LPeg 1.1.0 (the hash test of
    //    `sources.rs`) with the changes of `build.rs`, compiled against the
    //    headers of the same Lua 5.4.8 that this state runs, so the
    //    `lua_State` layout and the `lua_CFunction` convention agree.
    // 2. LPeg uses only the Lua C API and `weavon_state.c`. Each pattern and
    //    its compiled code are userdata. The C frame of a match owns the
    //    capture list and the backtrack stack, and the collector keeps the
    //    values that the match reads. All this memory comes from the
    //    allocator of the state, so the memory limit applies, and no C code
    //    frees memory that a match still reads. LPeg reports each error with
    //    `lua_error`. Lua
    //    calls each C function inside a protected call of `mlua`, so a
    //    `longjmp` of LPeg never crosses a Rust frame.
    // 3. A pattern can call a Lua or Rust function (a function capture).
    //    That call goes through `lua_call` as from any C library, for
    //    example `table.sort`, and `mlua` converts each Rust error at its
    //    own boundary.
    // 4. LPeg reads no file, starts no process and loads no code, so the
    //    function adds no access to restricted mode.
    Ok(unsafe { lua.create_c_function(ffi::luaopen_lpeg) }?)
}

/// Gives `lua` the modules `lpeg` and `re` as Pandoc has them.
///
/// `re` reads the metatable of patterns when it loads (`re.lua` line 17).
/// So restricted and sandboxed mode hide that metatable after `re` loads.
pub(crate) fn install(lua: &Lua, mode: Mode) -> Peek<()> {
    let open_lpeg = lpeg_opener(lua)?;
    let lpeg = load_module(lua, &open_lpeg, "lpeg")?;
    let globals = lua.globals();
    push::set_value(&globals, "lpeg", Value::Table(lpeg.clone()))?;
    let re = match mode {
        Mode::Full => {
            let package = push::get_table(&globals, "package")?;
            let loaded = push::get_table(&package, "loaded")?;
            push::set_value(&loaded, "lpeg", Value::Table(lpeg.clone()))?;
            let re = load_module(lua, &re_loader(lua)?, "re")?;
            push::set_value(&loaded, "re", Value::Table(re.clone()))?;
            let searchers = push::get_table(&package, "searchers")?;
            let re_src = push::text(lua, crate::chunks::re())?;
            let search = lua
                .load(cold!("local l,s,ld=... return function(n) if n=='lpeg' then return l elseif n=='re' then return assert(ld(s,s)) end return nil end"))
                .into_function()?;
            let load = push::get_value(&globals, "load")?;
            let search = push::call(&search, vec![Value::Function(open_lpeg), re_src, load])?;
            push::raw_set_index(&searchers, searchers.raw_len() + 1, search)?;
            re
        }
        Mode::Restricted => restricted_re(lua, lpeg)?,
        Mode::Sandboxed => {
            let re = restricted_re(lua, lpeg.clone())?;
            let package = push::get_table(&globals, "package")?;
            let loaded = push::get_table(&package, "loaded")?;
            push::set_value(&loaded, "lpeg", Value::Table(lpeg.clone()))?;
            push::set_value(&loaded, "re", Value::Table(re.clone()))?;
            re
        }
    };
    if mode != Mode::Full {
        let hide = cold!("getmetatable(lpeg.P(0)).__metatable = false");
        push::call(&push::load(lua, hide, "=weavon lpeg")?, Vec::new())?;
    }
    push::set_value(&globals, "re", Value::Table(re))
}

/// Calls the loader of a module with the name of the module, as `require` does.
fn load_module(lua: &Lua, loader: &Function, name: &str) -> Peek<Table> {
    let name = push::text(lua, name)?;
    push::expect_table(push::call(loader, vec![name])?)
}

/// Loads `re.lua` as a function that returns the module.
///
/// Pandoc loads `re.lua` as a string chunk, so its chunk name is the text
/// itself, and an error of `re` starts with `[string "--..."]:LINE:`.
fn re_loader(lua: &Lua) -> Peek<Function> {
    let source = crate::chunks::re();
    push::load(lua, source, source)
}

/// Loads `re` without `require`, which restricted mode does not have: the
/// chunk sees the globals and a `require` that gives `lpeg`.
fn restricted_re(lua: &Lua, lpeg: Table) -> Peek<Table> {
    let environment = lua.create_table()?;
    push::set_value(
        &environment,
        "require",
        Value::Function(push::const_fn(lua, Value::Table(lpeg))?),
    )?;
    let meta = lua.create_table()?;
    push::set_value(&meta, "__index", Value::Table(lua.globals()))?;
    environment.set_metatable(Some(meta))?;
    let source = crate::chunks::re();
    let loader = lua
        .load(source)
        .set_name(source)
        .set_environment(environment)
        .into_function()?;
    load_module(lua, &loader, "re")
}
