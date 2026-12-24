//! The libraries `lpeg` and `re` of LPeg 1.1.0 (ADR 19).
//!
//! Pandoc gives both modules to each Lua state: as the globals `lpeg` and
//! `re`, in `package.loaded`, and through a fifth entry of
//! `package.searchers` that finds them again after a script removes them
//! from `package.loaded`. LPeg has no file, network or process access, so
//! restricted mode gets the two globals too. `build.rs` instruments the
//! LPeg VM and capture loops in `$OUT_DIR` to poll deadlines, cancellation
//! tokens, and the instruction budget, while the memory limit counts the
//! stacks of LPeg, which are Lua userdata.

use mlua::{Function, Lua, Table, Value};

use crate::runtime::Mode;

#[allow(unsafe_code, reason = "declares `luaopen_lpeg` of the C library LPeg")]
mod ffi {
    unsafe extern "C-unwind" {
        /// The entry function of LPeg in `lptree.c`.
        pub(super) fn luaopen_lpeg(state: *mut mlua::ffi::lua_State) -> std::ffi::c_int;
    }
}

/// Returns `luaopen_lpeg` as a Lua function.
///
/// This function holds the second `unsafe` call of the crate (ADR 19).
#[allow(
    unsafe_code,
    reason = "makes a Lua function from `luaopen_lpeg` with `create_c_function`"
)]
fn lpeg_opener(lua: &Lua) -> mlua::Result<Function> {
    // SAFETY: `create_c_function` is `unsafe` because Lua runs the C
    // function without a check. The argument for `luaopen_lpeg` has four
    // parts.
    // 1. The function is `luaopen_lpeg` of LPeg 1.1.0 (the hash test of
    //    `sources.rs`) with the changes of `build.rs`, compiled against the
    //    headers of the same Lua 5.4.8 that this state runs, so the
    //    `lua_State` layout and the `lua_CFunction` convention agree.
    // 2. LPeg uses only the Lua C API. Each pattern, compiled code block
    //    and stack of LPeg is a userdata that the garbage collector owns, so
    //    the memory limit of `mlua` applies and no C code frees memory that
    //    a match still reads. LPeg reports each error with `lua_error`. Lua
    //    calls each C function inside a protected call of `mlua`, so a
    //    `longjmp` of LPeg never crosses a Rust frame.
    // 3. A pattern can call a Lua or Rust function (a function capture).
    //    That call goes through `lua_call` as from any C library, for
    //    example `table.sort`, and `mlua` converts each Rust error at its
    //    own boundary.
    // 4. LPeg reads no file, starts no process and loads no code, so the
    //    function adds no access to restricted mode.
    unsafe { lua.create_c_function(ffi::luaopen_lpeg) }
}

/// Gives `lua` the modules `lpeg` and `re` as Pandoc has them.
///
/// `re` reads the metatable of patterns when it loads (`re.lua` line 17).
/// So restricted and sandboxed mode hide that metatable after `re` loads.
pub(crate) fn install(lua: &Lua, mode: Mode) -> mlua::Result<()> {
    let open_lpeg = lpeg_opener(lua)?;
    let lpeg: Table = open_lpeg.call("lpeg")?;
    let globals = lua.globals();
    crate::push::set_value(&globals, "lpeg", Value::Table(lpeg.clone()))?;
    let re = match mode {
        Mode::Full => {
            let package = crate::push::get_table(&globals, "package")?;
            let loaded = crate::push::get_table(&package, "loaded")?;
            crate::push::set_value(&loaded, "lpeg", Value::Table(lpeg.clone()))?;
            let re: Table = re_loader(lua)?.call("re")?;
            crate::push::set_value(&loaded, "re", Value::Table(re.clone()))?;
            let searchers = crate::push::get_table(&package, "searchers")?;
            let re_src = crate::push::text(lua, crate::chunks::re())?;
            let search = lua
                .load("local l,s,ld=... return function(n) if n=='lpeg' then return l elseif n=='re' then return assert(ld(s,s)) end return nil end")
                .call::<Function>((open_lpeg, re_src, crate::push::get_value(&globals, "load")?))?;
            searchers.push(search)?;
            re
        }
        Mode::Restricted => restricted_re(lua, lpeg)?,
        Mode::Sandboxed => {
            let re = restricted_re(lua, lpeg.clone())?;
            let package = crate::push::get_table(&globals, "package")?;
            let loaded = crate::push::get_table(&package, "loaded")?;
            crate::push::set_value(&loaded, "lpeg", Value::Table(lpeg.clone()))?;
            crate::push::set_value(&loaded, "re", Value::Table(re.clone()))?;
            re
        }
    };
    if mode != Mode::Full {
        lua.load("getmetatable(lpeg.P(0)).__metatable = false")
            .set_name("=weavon lpeg")
            .exec()?;
    }
    Ok(crate::push::set_value(&globals, "re", Value::Table(re))?)
}

/// Loads `re.lua` as a function that returns the module.
///
/// Pandoc loads `re.lua` as a string chunk, so its chunk name is the text
/// itself, and an error of `re` starts with `[string "--..."]:LINE:`.
fn re_loader(lua: &Lua) -> mlua::Result<Function> {
    let source = crate::chunks::re();
    lua.load(source).set_name(source).into_function()
}

/// Loads `re` without `require`, which restricted mode does not have: the
/// chunk sees the globals and a `require` that gives `lpeg`.
fn restricted_re(lua: &Lua, lpeg: Table) -> mlua::Result<Table> {
    let environment = lua.create_table()?;
    crate::push::set_value(
        &environment,
        "require",
        Value::Function(crate::push::const_fn(lua, Value::Table(lpeg))?),
    )?;
    let meta = lua.create_table()?;
    crate::push::set_value(&meta, "__index", Value::Table(lua.globals()))?;
    environment.set_metatable(Some(meta))?;
    let source = crate::chunks::re();
    lua.load(source)
        .set_name(source)
        .set_environment(environment)
        .call("re")
}
