//! Audited C bridge helpers for `weavon-lua`.
//!
//! Exposes true `lua_CFunction` closures compiled from `src/bridge.c` so that:
//! - tail calls to `pandoc.*` functions, constructors, methods, and metamethods
//!   preserve Lua caller frames in tracebacks (I-LUA-01, I-LUA-22);
//! - errors raised from Rust can be either plain Lua strings or `PandocError`
//!   userdata without `mlua` wrapping them in `WrappedFailure` (I-LUA-10, I-LUA-20);
//! - the replaced `os.getenv` is a C function that preserves the exact
//!   Lua argument-error formatting on tail calls (I-LUA-26).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use mlua::{
    FromLuaMulti, Function, IntoLua, IntoLuaMulti, Lua, MultiValue, Table, Value, Variadic,
};

use crate::peek::{LuaText as _, Peek, PeekError};
use crate::push;
use crate::runtime::VmControl;

#[allow(
    unsafe_code,
    reason = "declares the C functions of `bridge.c` and of the other C files of `src`"
)]
mod ffi {
    use mlua_sys::lua_State;

    unsafe extern "C-unwind" {
        pub(super) fn weavon_c_wrap(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_c_slot_wrap(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_set_list_functions(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_make_object_access(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_seal_types(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_metatable_name(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_make_changed_objects(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_make_msgh(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_make_getenv(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_install_ctrl(state: *mut lua_State, ctrl: *mut std::ffi::c_void);
        pub(super) fn weavon_set_host_hook(state: *mut lua_State, steps: std::ffi::c_int);
        pub(super) fn weavon_refuse_finalizers(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_track_files(state: *mut lua_State) -> std::ffi::c_int;
        pub(super) fn weavon_close_finalizers(state: *mut lua_State);
        pub(super) fn weavon_has_table_finalizers(state: *mut lua_State) -> std::ffi::c_int;
    }

    unsafe extern "C" {
        pub(super) fn weavon_user_home(out: *mut std::ffi::c_char, cap: usize) -> std::ffi::c_int;
        pub(super) fn weavon_stack_left(at: *const std::ffi::c_void) -> usize;
    }
}

#[allow(unsafe_code, reason = "writes to a raw C buffer from the caller")]
unsafe fn write_to_c_buf(msg: &str, buf: *mut c_char, cap: usize) -> usize {
    if buf.is_null() || cap == 0 {
        return 0;
    }
    let bytes = msg.as_bytes();
    let mut len = bytes.len().min(cap);
    while len > 0 && !msg.is_char_boundary(len) {
        len -= 1;
    }
    // SAFETY: `buf` is a valid writable buffer of at least `cap` bytes supplied by
    // `bridge.c`, and `len <= cap`.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast::<u8>(), len);
    }
    len
}

/// Polled from C loops in `lstrlib.c`, `ltablib.c`, `lpvm.c`, and `lpcap.c`.
/// Never panics and never invokes Lua `longjmp`; returns the length of the
/// interrupt message written to `buf`, or `0` to continue.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C symbol that `src/bridge.c` calls with a raw control pointer"
)]
#[unsafe(no_mangle)]
pub(crate) extern "C" fn weavon_check_interrupt_rs(
    ctrl: *mut c_void,
    steps: u64,
    buf: *mut c_char,
    cap: usize,
) -> usize {
    if ctrl.is_null() {
        return 0;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctrl` is an active `Rc<VmControl>` pointer that the Lua
        // state owns until `lua_close`.
        let control = unsafe { &*(ctrl as *const VmControl) };
        match control.tick(steps) {
            Some(msg) => unsafe { write_to_c_buf(&msg, buf, cap) },
            None => 0,
        }
    }));
    result.unwrap_or(0)
}

/// Returns `1` when `ctrl` has recorded a terminal stop or fatal error, else `0`.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C symbol that `src/bridge.c` calls with a raw control pointer"
)]
#[unsafe(no_mangle)]
pub(crate) extern "C" fn weavon_is_stopped_rs(ctrl: *mut c_void) -> std::ffi::c_int {
    if ctrl.is_null() {
        return 0;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctrl` is an active `Rc<VmControl>` pointer that the Lua
        // state owns until `lua_close`.
        let control = unsafe { &*(ctrl as *const VmControl) };
        std::ffi::c_int::from(control.is_stopped())
    }));
    result.unwrap_or(0)
}

/// Returns the already-recorded interrupt or fatal message for unwinding
/// uncatchable stops out of `pcall`/`xpcall`/`coroutine.resume`.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C symbol that `src/bridge.c` calls with a raw control pointer"
)]
#[unsafe(no_mangle)]
pub(crate) extern "C" fn weavon_stopped_message_rs(
    ctrl: *mut c_void,
    buf: *mut c_char,
    cap: usize,
) -> usize {
    if ctrl.is_null() {
        return 0;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctrl` is an active `Rc<VmControl>` pointer that the Lua
        // state owns until `lua_close`.
        let control = unsafe { &*(ctrl as *const VmControl) };
        match control.stopped_message() {
            Some(msg) => unsafe { write_to_c_buf(&msg, buf, cap) },
            None => 0,
        }
    }));
    result.unwrap_or(0)
}

/// Returns `1` when `lua_used + host_used + extra_bytes` fits inside
/// `RuntimeLimits::max_memory` (or when no memory limit is set), else `0`.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C symbol that `src/bridge.c` calls with a raw control pointer"
)]
#[unsafe(no_mangle)]
pub(crate) extern "C" fn weavon_check_alloc_rs(
    ctrl: *mut c_void,
    lua_used: usize,
    extra_bytes: usize,
) -> std::ffi::c_int {
    if ctrl.is_null() {
        return 1;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctrl` is an active `Rc<VmControl>` pointer that the Lua
        // state owns until `lua_close`.
        let control = unsafe { &*(ctrl as *const VmControl) };
        std::ffi::c_int::from(control.check_alloc(lua_used, extra_bytes))
    }));
    result.unwrap_or(1)
}

/// Marks the state of `ctrl`, so the pool does not use it again.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C symbol that `src/bridge.c` calls with a raw control pointer"
)]
#[unsafe(no_mangle)]
pub(crate) extern "C" fn weavon_taint_rs(ctrl: *mut c_void) {
    if ctrl.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctrl` is an active `Rc<VmControl>` pointer that the Lua
        // state owns until `lua_close`.
        let control = unsafe { &*(ctrl as *const VmControl) };
        control.taint();
    }));
}

/// Releases the `Rc<VmControl>` reference of the Lua state on `lua_close`.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C symbol that `lstate.c` calls with a raw control pointer"
)]
#[unsafe(no_mangle)]
pub(crate) extern "C" fn weavon_ctrl_drop_rs(ctrl: *mut c_void) {
    if ctrl.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctrl` was produced by `Rc::into_raw` in `install_control`, and
        // `close_state` calls this function once, after the last use of `ctrl`.
        unsafe {
            drop(Rc::from_raw(ctrl as *const VmControl));
        }
    }));
}

/// Runs `step` in the protected call of `exec_raw`.
///
/// # Safety
///
/// `step` must leave the stack of the state as it was.
#[allow(unsafe_code, reason = "calls `exec_raw`")]
#[inline(never)]
unsafe fn protected(
    lua: &Lua,
    step: &mut dyn FnMut(*mut mlua::ffi::lua_State),
) -> mlua::Result<()> {
    // SAFETY: the caller promises that `step` leaves the stack as it was.
    unsafe { lua.exec_raw((), step) }
}

/// Gives `control` to the Lua state, so instrumented C loops in Lua and LPeg
/// can poll deadlines, cancellation tokens, and instruction budgets.
/// `LuaRuntime::build` calls this function one time for each state, because a
/// second call does not release the first control.
#[allow(
    unsafe_code,
    reason = "calls the C function `weavon_install_ctrl` in `exec_raw`"
)]
pub(crate) fn install_control(lua: &Lua, control: Rc<VmControl>) -> Peek<()> {
    // SAFETY: `weavon_install_ctrl` stores the pointer in a field of the
    // state. It raises no error and changes no stack slot. `close_state` in
    // `lstate.c` gives the pointer back to `weavon_ctrl_drop_rs`.
    unsafe {
        let control = Rc::into_raw(control).cast_mut().cast();
        protected(lua, &mut |state| ffi::weavon_install_ctrl(state, control))
    }?;
    Ok(())
}

/// Gives each thread of the state the hook that charges `steps` steps after
/// each `steps` instructions.
#[allow(
    unsafe_code,
    reason = "calls the C function `weavon_set_host_hook` in `exec_raw`"
)]
pub(crate) fn set_host_hook(lua: &Lua, steps: std::ffi::c_int) -> Peek<()> {
    // SAFETY: `weavon_set_host_hook` stores `steps` in a field of the state
    // and calls `lua_sethook` for each thread that the collector owns. These
    // calls allocate no memory, raise no error and change no stack slot.
    unsafe { protected(lua, &mut |state| ffi::weavon_set_host_hook(state, steps)) }?;
    Ok(())
}

pub(crate) fn refuse_finalizers(lua: &Lua, message: &str, allowed: Option<Table>) -> Peek<()> {
    let refuse = bridge_fn(lua, ffi::weavon_refuse_finalizers)?;
    let mut arguments = vec![push::text(lua, message)?];
    arguments.extend(allowed.map(Value::Table));
    push::call(&refuse, arguments)?;
    Ok(())
}

pub(crate) fn seal_types(lua: &Lua, types: Table) -> Peek<()> {
    let seal = bridge_fn(lua, ffi::weavon_seal_types)?;
    push::call(&seal, vec![Value::Table(types)])?;
    Ok(())
}

pub(crate) fn track_files(lua: &Lua) -> Peek<Table> {
    let track = bridge_fn(lua, ffi::weavon_track_files)?;
    push::expect_table(push::call(&track, Vec::new())?)
}

#[allow(
    unsafe_code,
    reason = "calls the C function `weavon_close_finalizers` in `exec_raw`"
)]
pub(crate) fn close_finalizers(lua: &Lua) {
    // SAFETY: `weavon_close_finalizers` runs in the protected call of
    // `exec_raw` and changes no stack slot of the caller. It runs each
    // finalizer in a protected call of its own, as `lua_close` does, so no
    // error leaves it.
    let _ = unsafe { protected(lua, &mut |state| ffi::weavon_close_finalizers(state)) };
}

#[allow(
    unsafe_code,
    reason = "reads finalizer lists with `weavon_has_table_finalizers` in `exec_raw`"
)]
pub(crate) fn has_table_finalizers(lua: &Lua) -> bool {
    let mut found = true;
    // SAFETY: `weavon_has_table_finalizers` only reads `g->strt`,
    // `g->l_registry`, `g->finobj`, and `g->tobefnz`. It allocates no memory,
    // triggers no GC, runs no metamethods, raises no error, and changes no
    // stack slot.
    let ok = unsafe {
        protected(lua, &mut |state| {
            found = ffi::weavon_has_table_finalizers(state) != 0;
        })
    }
    .is_ok();
    !ok || found
}

#[allow(unsafe_code, reason = "calls the C function `weavon_stack_left`")]
fn stack_left() -> usize {
    let here = 0u8;
    // SAFETY: `weavon_stack_left` compares the address of `here` with the
    // limits of the stack of the current thread and reads no memory there.
    unsafe { ffi::weavon_stack_left(std::ptr::from_ref(&here).cast()) }
}

const HOST_LEVEL_STACK: usize = if cfg!(debug_assertions) {
    12 << 10
} else {
    3 << 10
};

const FORMAT_LEVEL_STACK: usize = if cfg!(debug_assertions) {
    32 << 10
} else {
    8 << 10
};

const SPARE_LEVELS: usize = 8;

fn stack_for(levels: usize, level_stack: usize) -> usize {
    levels
        .saturating_add(SPARE_LEVELS)
        .saturating_mul(level_stack)
}

pub(crate) fn ensure_stack(levels: usize) -> Peek<()> {
    if stack_left() > stack_for(levels, HOST_LEVEL_STACK) {
        Ok(())
    } else {
        Err(PeekError::throw("C stack overflow".into()))
    }
}

pub(crate) fn on_enough_stack<R: Send>(levels: usize, work: impl FnOnce() -> R + Send) -> Peek<R> {
    let mut work = Some(work);
    let mut result = None;
    let mut step = || result = work.take().map(|work| work());
    run_on_enough_stack(levels, &mut step)?;
    result.ok_or_else(|| PeekError::throw("C stack overflow".into()))
}

trait StackWork: Send {
    fn run(&mut self);
}

impl<F: FnMut() + Send> StackWork for F {
    fn run(&mut self) {
        self();
    }
}

#[inline(never)]
fn run_on_enough_stack(levels: usize, work: &mut dyn StackWork) -> Peek<()> {
    let need = stack_for(levels, FORMAT_LEVEL_STACK);
    if stack_left() > need {
        work.run();
        return Ok(());
    }
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .stack_size(need)
            .spawn_scoped(scope, || work.run())
            .map_err(|_| PeekError::throw("C stack overflow".into()))?;
        thread
            .join()
            .map_err(|panic| std::panic::resume_unwind(panic))
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HookState {
    function: usize,
    mask: std::ffi::c_int,
    count: std::ffi::c_int,
}

#[allow(
    unsafe_code,
    reason = "reads the hook of a thread with the Lua C API in `exec_raw`"
)]
pub(crate) fn hook_state(lua: &Lua) -> HookState {
    let mut hook = HookState::default();
    // SAFETY: the closure only reads the hook fields of the thread with
    // `lua_gethook`, `lua_gethookmask` and `lua_gethookcount`. These calls
    // change no stack slot and raise no error.
    let _ = unsafe {
        protected(lua, &mut |state| {
            hook = HookState {
                function: mlua::ffi::lua_gethook(state).map_or(0, |f| f as usize),
                mask: mlua::ffi::lua_gethookmask(state),
                count: mlua::ffi::lua_gethookcount(state),
            };
        })
    };
    hook
}

/// Gives the hook of `lua` a count event for each instruction.
#[cfg(test)]
#[allow(
    unsafe_code,
    reason = "sets the hook of a thread with the Lua C API in `exec_raw`"
)]
pub(crate) fn count_each_instruction(lua: &Lua) {
    // SAFETY: the closure gives the thread the hook and the mask that it has
    // and only changes the count. These calls change no stack slot and raise
    // no error.
    let _ = unsafe {
        lua.exec_raw::<()>((), |state| {
            let hook = mlua::ffi::lua_gethook(state);
            let mask = mlua::ffi::lua_gethookmask(state);
            mlua::ffi::lua_sethook(state, hook, mask, 1);
        })
    };
}

#[cfg(test)]
#[allow(
    unsafe_code,
    reason = "makes a Lua function from `luaopen_debug` with `create_c_function`"
)]
pub(crate) fn debug_library(lua: &Lua) -> mlua::Result<Table> {
    // SAFETY: `luaopen_debug` is the function of `ldblib.c` that this crate
    // compiles with the Lua 5.4.8 headers. It takes no argument, pushes one
    // new table with `luaL_newlib` and raises errors only with `lua_error`
    // inside the protected call of `Function::call`.
    let open = unsafe { lua.create_c_function(mlua::ffi::luaopen_debug) }?;
    open.call(())
}

/// Resolves the current user's home directory from the OS user database when
/// `HOME` is absent from the active Lua environment (I-LUA-19).
#[allow(
    unsafe_code,
    reason = "calls the C function `weavon_user_home` with a raw buffer"
)]
pub(crate) fn user_home_dir() -> Option<String> {
    let mut buf = [0u8; 4096];
    // SAFETY: `buf` is a writable stack buffer of length `buf.len()`, and
    // `weavon_user_home` writes at most `cap - 1` bytes plus a trailing NUL
    // and returns the byte count or `-1`.
    let len = unsafe { ffi::weavon_user_home(buf.as_mut_ptr().cast(), buf.len()) };
    if len <= 0 {
        return None;
    }
    let bytes = buf.get(..usize::try_from(len).ok()?)?;
    Some(crate::peek::text_from_bytes(bytes).into_string())
}

/// Returns the `__name` of the metatable of a userdata, for example `FILE*`.
pub(crate) fn metatable_name(lua: &Lua, userdata: &Value) -> Option<String> {
    let read = bridge_fn(lua, ffi::weavon_metatable_name).ok()?;
    match push::call(&read, vec![userdata.clone()]).ok()? {
        Value::String(name) => Some(name.text().into_string()),
        _ => None,
    }
}

/// Wraps one audited `src/bridge.c` function as a Lua C function.
#[allow(
    unsafe_code,
    reason = "makes a Lua function from a C function with `create_c_function`"
)]
fn bridge_fn(lua: &Lua, func: mlua::ffi::lua_CFunction) -> Peek<Function> {
    // SAFETY: `func` is one of the `lua_CFunction`s that `mod ffi` declares. They
    // are in `src/bridge.c`, `src/list.c` and `src/weavon_finalizer.c`, and
    // `build.rs` compiles them against the headers of the Lua 5.4.8 of this
    // crate. A function that a script can call checks its arguments. Only this
    // module calls the other functions, and it gives them the correct
    // arguments. Each function raises an error only with `lua_error` or
    // `luaL_error` inside a protected call, so no error crosses a Rust frame.
    Ok(unsafe { lua.create_c_function(func) }?)
}

type NativeFunction = dyn Fn(&Lua, Vec<Value>) -> mlua::Result<Vec<Value>>;

pub(crate) fn native_function(
    lua: &Lua,
    function: impl Fn(&Lua, Vec<Value>) -> mlua::Result<Vec<Value>> + 'static,
) -> Peek<Value> {
    boxed_function(lua, Box::new(function))
}

#[inline(never)]
fn boxed_function(lua: &Lua, function: Box<NativeFunction>) -> Peek<Value> {
    let function = lua.create_function(move |lua, arguments: Variadic<Value>| {
        function(lua, arguments.into()).map(MultiValue::from_vec)
    })?;
    Ok(Value::Function(function))
}

/// Installs the C bridge helpers onto `native`.
pub(crate) fn install(lua: &Lua, native: &Table) -> Peek<()> {
    let functions: [(&str, mlua::ffi::lua_CFunction); 5] = [
        ("c_wrap", ffi::weavon_c_wrap),
        ("c_slot_wrap", ffi::weavon_c_slot_wrap),
        ("set_list_functions", ffi::weavon_set_list_functions),
        ("make_object_access", ffi::weavon_make_object_access),
        ("make_getenv", ffi::weavon_make_getenv),
    ];
    for (name, function) in functions {
        push::set_value(native, name, Value::Function(bridge_fn(lua, function)?))?;
    }
    let unwrap_error = native_function(lua, |lua, arguments| {
        let text = match push::nth(&arguments, 0) {
            Value::String(s) => return Ok(vec![Value::String(s)]),
            Value::Error(err) => crate::runtime::message(&err),
            other => match crate::typed::host::<crate::log::LuaError>(lua, &other) {
                Some(err) => return Ok(vec![Value::String(err.0.clone())]),
                None => other.to_string()?,
            },
        };
        Ok(vec![push::text(lua, &text)?])
    })?;
    let make_msgh = bridge_fn(lua, ffi::weavon_make_msgh)?;
    let msgh = push::expect_function(push::call(&make_msgh, vec![unwrap_error])?)?;
    push::set_value(native, "trace", Value::Function(msgh.clone()))?;
    let make_changed_objects = bridge_fn(lua, ffi::weavon_make_changed_objects)?;
    let converters = vec![
        push::text(lua, "__toinline")?,
        push::text(lua, "__toblock")?,
    ];
    lua.set_app_data(Handles {
        msgh,
        changed_objects: push::expect_function(push::call(&make_changed_objects, converters)?)?,
        metatables: Vec::new(),
    });
    Ok(())
}

struct Handles {
    msgh: Function,
    changed_objects: Function,
    metatables: Vec<(String, Table)>,
}

fn missing(name: &str) -> mlua::Error {
    mlua::Error::runtime(weavon_ast::join_text!("internal error: no ", name))
}

pub(crate) fn keep_metatable(lua: &Lua, name: String, metatable: Table) -> Peek<()> {
    lua.app_data_mut::<Handles>()
        .ok_or_else(|| missing("handles"))?
        .metatables
        .push((name, metatable));
    Ok(())
}

pub(crate) fn metatable(lua: &Lua, name: &str) -> Peek<Table> {
    lua.app_data_ref::<Handles>()
        .and_then(|handles| {
            let mut metatables = handles.metatables.iter();
            metatables
                .find(|(key, _)| key == name)
                .map(|(_, metatable)| metatable.clone())
        })
        .ok_or_else(|| missing(name).into())
}

pub(crate) enum ChangedObjects {
    NoneOrConverter,
    UniqueAndShallow,
    InnermostFirst(Table),
    TooDeep,
}

pub(crate) fn changed_objects(lua: &Lua, cache: &Table, max_depth: usize) -> Peek<ChangedObjects> {
    let function = lua
        .app_data_ref::<Handles>()
        .map(|handles| handles.changed_objects.clone())
        .ok_or_else(|| missing("handles"))?;
    let limit = i64::try_from(max_depth).unwrap_or(i64::MAX);
    let arguments = vec![Value::Table(cache.clone()), Value::Integer(limit)];
    Ok(match push::call(&function, arguments)? {
        Value::Table(objects) => ChangedObjects::InnermostFirst(objects),
        Value::Boolean(false) => ChangedObjects::UniqueAndShallow,
        Value::Boolean(true) => ChangedObjects::TooDeep,
        _ => ChangedObjects::NoneOrConverter,
    })
}

/// Calls `func` with `args` through a direct host `lua_pcall` using
/// `weavon_msgh`, so user code calling `debug.traceback()` never sees an extra
/// `[C]: in ?` wrapper frame beneath the chunk or filter callback.
#[allow(
    unsafe_code,
    reason = "calls the raw Lua C API, `lua_pcall` among others, on the Lua state"
)]
#[cfg_attr(weavon_dist, optimize(speed))]
pub(crate) fn pcall_traced(
    lua: &Lua,
    func: Value,
    args: MultiValue,
) -> mlua::Result<Result<MultiValue, String>> {
    let control = lua.app_data_ref::<Rc<VmControl>>().map(|c| Rc::clone(&c));
    if let Some(msg) = control.as_deref().and_then(VmControl::stopped_message) {
        return Ok(Err(msg));
    }
    let msgh = lua
        .app_data_ref::<Handles>()
        .map(|handles| handles.msgh.clone())
        .ok_or_else(|| missing("handles"))?;
    lua.exec_raw_lua(|rawlua| {
        // SAFETY: `rawlua` holds the exclusive lock on `lua`'s C state for this
        // closure. `TopGuard` restores the stack top on every exit path, stack
        // slots are checked before pushing, and `lua_pcall` catches any Lua
        // error before returning to Rust.
        unsafe {
            let state = rawlua.state();
            struct TopGuard(*mut mlua::ffi::lua_State, std::ffi::c_int);
            impl Drop for TopGuard {
                fn drop(&mut self) {
                    unsafe {
                        mlua::ffi::lua_settop(self.0, self.1);
                    }
                }
            }
            let top = mlua::ffi::lua_gettop(state);
            let _guard = TopGuard(state, top);
            let nargs = std::ffi::c_int::try_from(args.len())
                .map_err(|_| mlua::Error::RuntimeError("too many arguments".into()))?;
            if mlua::ffi::lua_checkstack(state, nargs.saturating_add(4)) == 0 {
                return Err(mlua::Error::MemoryError("stack overflow".into()));
            }
            msgh.push_into_stack(rawlua)?;
            let msgh_idx = top + 1;
            func.push_into_stack(rawlua)?;
            let pushed = args.push_into_stack_multi(rawlua)?;
            let status = mlua::ffi::lua_pcall(state, pushed, mlua::ffi::LUA_MULTRET, msgh_idx);
            if status == mlua::ffi::LUA_OK {
                if mlua::ffi::lua_checkstack(state, 2) == 0 {
                    return Err(mlua::Error::MemoryError("stack overflow".into()));
                }
                let nresults = mlua::ffi::lua_gettop(state) - msgh_idx;
                let results = MultiValue::from_stack_multi(nresults, rawlua)?;
                Ok(Ok(results))
            } else if let Some(msg) = control.as_deref().and_then(VmControl::stopped_message) {
                Ok(Err(msg))
            } else {
                let message = if mlua::ffi::lua_type(state, -1) == mlua::ffi::LUA_TSTRING {
                    let mut len = 0usize;
                    let ptr = mlua::ffi::lua_tolstring(state, -1, &mut len);
                    if ptr.is_null() {
                        String::new()
                    } else {
                        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), len);
                        crate::peek::text_from_bytes(bytes).into_string()
                    }
                } else {
                    "the filter failed with an error that is not a string".to_string()
                };
                Ok(Err(message))
            }
        }
    })
}
