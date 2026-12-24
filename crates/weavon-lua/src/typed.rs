//! The userdata values of this crate.
//!
//! Each value has the metatable of its type name, so Lua shows that name in
//! its messages, as in Pandoc. All of them share one Rust type and one
//! finalizer. `src/bridge.c` makes the userdata and tells it from each other
//! userdata.

use std::any::Any;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::mem::ManuallyDrop;
use std::rc::Rc;

use mlua::{FromLua as _, IntoLua as _, Lua, Table, Value};
use mlua_sys::lua_State;

use crate::object::Node;
use crate::peek::{LuaText as _, Peek, PeekError};
use crate::push;

enum Payload {
    Node(Node),
    Host(&'static str, Rc<dyn Any>),
}

/// The Rust value in one userdata. It is `None` after the collector finalized
/// the userdata: a finalizer of a script can still reach the userdata then.
type Slot = RefCell<Option<Payload>>;

// `LUAI_MAXALIGN` of `luaconf.h` gives a userdata at least this alignment.
const _: () = assert!(align_of::<Slot>() <= align_of::<f64>());

/// A Rust type that Lua gets as a userdata value.
pub(crate) trait HostType: Any {
    /// The type name in the metatable and in the messages.
    const NAME: &'static str;
}

/// `weavon_value_source` of `src/bridge.c`.
#[repr(C)]
struct Source {
    type_name: *const c_char,
    type_name_len: usize,
    value: *const c_void,
    size: usize,
}

#[allow(unsafe_code, reason = "declares the C functions of `src/bridge.c`")]
mod ffi {
    use super::{c_int, c_void, lua_State};

    unsafe extern "C-unwind" {
        pub(super) fn weavon_new_value(state: *mut lua_State) -> c_int;
        pub(super) fn weavon_value(state: *mut lua_State, index: c_int) -> *mut c_void;
    }
}

/// Drops the Rust value of a userdata that the collector finalizes.
#[allow(
    unsafe_code,
    reason = "exports an unmangled C symbol that `src/bridge.c` calls with a raw pointer"
)]
#[unsafe(no_mangle)]
pub(crate) extern "C" fn weavon_drop_value_rs(slot: *mut c_void) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `weavon_value_gc` gives the address of the `Slot` that
        // `weavon_new_value` moved into a live userdata block. The block is
        // never written again except through this `RefCell`.
        let slot = unsafe { &*slot.cast::<Slot>() };
        let payload = slot
            .try_borrow_mut()
            .ok()
            .and_then(|mut value| value.take());
        drop(payload);
    }));
}

#[allow(
    unsafe_code,
    reason = "calls `weavon_new_value` with `lua_pcall` and moves a Rust value into a userdata"
)]
fn create(lua: &Lua, type_name: &'static str, payload: Payload) -> Peek<Value> {
    let slot = ManuallyDrop::new(Slot::new(Some(payload)));
    let source = Source {
        type_name: type_name.as_ptr().cast(),
        type_name_len: type_name.len(),
        value: std::ptr::from_ref(&slot).cast(),
        size: size_of::<Slot>(),
    };
    let created = lua.exec_raw_lua(|raw| {
        let state = raw.state();
        // SAFETY: the stack has room for the two values that this block
        // pushes, and the block leaves the stack as it was. `lua_pcall`
        // catches each error of `weavon_new_value`, which reads `source`
        // only during the call.
        unsafe {
            if mlua::ffi::lua_checkstack(state, 2) == 0 {
                return Err((false, "stack overflow".to_owned()));
            }
            mlua::ffi::lua_pushcfunction(state, ffi::weavon_new_value);
            mlua::ffi::lua_pushlightuserdata(state, std::ptr::from_ref(&source).cast_mut().cast());
            let status = mlua::ffi::lua_pcall(state, 1, 1, 0);
            let result = Value::from_stack(-1, raw);
            mlua::ffi::lua_pop(state, 1);
            if status == mlua::ffi::LUA_OK {
                return Ok(result);
            }
            let message = match result {
                Ok(Value::String(message)) => message.text().into_string(),
                _ => String::new(),
            };
            Err((status == mlua::ffi::LUA_ERRMEM, message))
        }
    });
    match created {
        Ok(value) => Ok(value?),
        Err((no_memory, message)) => {
            // The userdata did not get the value.
            drop(ManuallyDrop::into_inner(slot));
            Err(if no_memory {
                PeekError::memory(message)
            } else {
                PeekError::throw(message)
            })
        }
    }
}

/// Returns the slot of a userdata of this crate.
#[allow(
    unsafe_code,
    reason = "reads the address of a userdata block with `weavon_value`"
)]
fn slot<'a>(lua: &'a Lua, value: &'a Value) -> Option<&'a Slot> {
    if !matches!(value, Value::UserData(_)) {
        return None;
    }
    lua.exec_raw_lua(|raw| {
        let state = raw.state();
        // SAFETY: the stack has room for the userdata and for the metatable
        // that `weavon_value` reads, and the block leaves the stack as it was.
        // A pointer that is not null is the address of a `Slot` in a userdata
        // block. The block does not move, and `value` keeps it alive in the
        // open state of `lua` for `'a`.
        unsafe {
            if mlua::ffi::lua_checkstack(state, 2) == 0 {
                return None;
            }
            value.push_into_stack(raw).ok()?;
            let slot = ffi::weavon_value(state, -1);
            mlua::ffi::lua_pop(state, 1);
            slot.cast::<Slot>().as_ref()
        }
    })
}

fn with_payload(lua: &Lua, value: &Value, read: &mut dyn FnMut(&Payload)) {
    if let Some(slot) = slot(lua, value)
        && let Ok(payload) = slot.try_borrow()
        && let Some(payload) = payload.as_ref()
    {
        read(payload);
    }
}

/// Makes a userdata value for `node`.
pub(crate) fn new_object(lua: &Lua, node: Node) -> Peek<Value> {
    create(lua, node.type_name(), Payload::Node(node))
}

/// Makes a userdata value for a Rust value that is no document element.
pub(crate) fn new_host<T: HostType>(lua: &Lua, value: T) -> Peek<Value> {
    create(lua, T::NAME, Payload::Host(T::NAME, Rc::new(value)))
}

/// Returns the Rust value of a userdata that [`new_host`] made for a `T`.
pub(crate) fn host<T: HostType>(lua: &Lua, value: &Value) -> Option<Rc<T>> {
    any_host(lua, value)?.downcast().ok()
}

fn any_host(lua: &Lua, value: &Value) -> Option<Rc<dyn Any>> {
    let mut host = None;
    with_payload(lua, value, &mut |payload| {
        if let Payload::Host(_, value) = payload {
            host = Some(Rc::clone(value));
        }
    });
    host
}

/// Returns the type name of a userdata value of this crate.
pub(crate) fn type_name(lua: &Lua, value: &Value) -> Option<&'static str> {
    let mut name = None;
    with_payload(lua, value, &mut |payload| {
        name = Some(match payload {
            Payload::Node(node) => node.type_name(),
            Payload::Host(name, _) => name,
        });
    });
    name
}

/// Returns the metatable of the userdata values with the type name `name`.
pub(crate) fn metatable(lua: &Lua, name: &str) -> Peek<Table> {
    let native: Table = lua.named_registry_value(crate::module::NATIVE)?;
    push::get_table(&push::get_table(&native, "typed")?, name)
}

/// Returns the type name of an object of the document model.
pub(crate) fn node_type_name(lua: &Lua, value: &Value) -> Option<&'static str> {
    with_node(lua, value, Node::type_name)
}

/// Calls `read` with the base of an object. Returns `None` when `value` is not
/// an object of the document model.
pub(crate) fn with_node<R>(lua: &Lua, value: &Value, read: impl FnOnce(&Node) -> R) -> Option<R> {
    let mut read = Some(read);
    let mut result = None;
    with_payload(lua, value, &mut |payload| {
        if let Payload::Node(node) = payload
            && let Some(read) = read.take()
        {
            result = Some(read(node));
        }
    });
    result
}

/// Replaces the base of an object that has the type of `node`.
pub(crate) fn replace_node(lua: &Lua, value: &Value, node: Node) -> bool {
    let Some(mut payload) = slot(lua, value).and_then(|slot| slot.try_borrow_mut().ok()) else {
        return false;
    };
    match payload.as_mut() {
        Some(Payload::Node(old)) if old.type_name() == node.type_name() => {
            *old = node;
            true
        }
        _ => false,
    }
}

/// Returns the caching table of a value of this crate when it exists.
#[allow(
    unsafe_code,
    reason = "reads the user value of a userdata with the Lua C API"
)]
pub(crate) fn cache_of(lua: &Lua, value: &Value) -> Option<Table> {
    if !matches!(value, Value::UserData(_)) {
        return None;
    }
    lua.exec_raw_lua(|raw| {
        let state = raw.state();
        // SAFETY: the stack has room for the userdata and for its metatable or
        // its user value, and the block leaves the stack as it was.
        // `weavon_value` and `lua_getiuservalue` raise no error.
        unsafe {
            if mlua::ffi::lua_checkstack(state, 2) == 0 {
                return None;
            }
            value.push_into_stack(raw).ok()?;
            if ffi::weavon_value(state, -1).is_null() {
                mlua::ffi::lua_pop(state, 1);
                return None;
            }
            let found = mlua::ffi::lua_getiuservalue(state, -1, 1) == mlua::ffi::LUA_TTABLE;
            let cache = found.then(|| Table::from_stack(-1, raw).ok()).flatten();
            mlua::ffi::lua_pop(state, 2);
            cache
        }
    })
}

/// Returns the caching table of a value of this crate. Makes the table when
/// the value has none.
#[allow(
    unsafe_code,
    reason = "sets the user value of a userdata with the Lua C API"
)]
pub(crate) fn ensure_cache(lua: &Lua, value: &Value) -> Peek<Table> {
    if let Some(cache) = cache_of(lua, value) {
        return Ok(cache);
    }
    if slot(lua, value).is_none() {
        return Err(PeekError::throw("internal error: no pandoc object".into()));
    }
    let cache = lua.create_table()?;
    lua.exec_raw_lua(|raw| {
        let state = raw.state();
        // SAFETY: the stack has room for the userdata and the table, and
        // `lua_settop` leaves the stack as it was. `lua_setiuservalue` takes
        // the table, allocates no memory and raises no error.
        unsafe {
            if mlua::ffi::lua_checkstack(state, 2) == 0 {
                return Err(mlua::Error::runtime("stack overflow"));
            }
            let top = mlua::ffi::lua_gettop(state);
            let pushed = value
                .push_into_stack(raw)
                .and_then(|()| (&cache).push_into_stack(raw));
            if pushed.is_ok() {
                mlua::ffi::lua_setiuservalue(state, -2, 1);
            }
            mlua::ffi::lua_settop(state, top);
            pushed
        }
    })?;
    Ok(cache)
}
