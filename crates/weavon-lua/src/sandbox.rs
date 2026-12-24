//! The Lua libraries `io`, `os` and `package` of sandboxed mode (ADR 30).

use mlua::{Function, Lua, Table, Value};

use crate::push;

/// The registry key of the control table of the sandbox libraries.
const CONTROL: &str = "weavon.sandbox";

/// Gives the state of sandboxed mode its libraries `io`, `os` and
/// `package`, and `require`, `loadfile` and `dofile`.
pub(crate) fn install(lua: &Lua) -> mlua::Result<Table> {
    let chunk = lua
        .load(crate::chunks::sandbox())
        .set_name("=weavon sandbox")
        .into_function()?;
    let mut results = push::call_all(&chunk, Vec::new())?.into_iter();
    let mut next = || push::expect_table(results.next().unwrap_or(Value::Nil));
    let (control, file_metatable) = (next()?, next()?);
    lua.set_named_registry_value(CONTROL, control)?;
    Ok(file_metatable)
}

/// Sets the operation function of the current conversion, or removes it.
pub(crate) fn activate(lua: &Lua, op: Option<Function>) -> mlua::Result<()> {
    let control: Table = lua.named_registry_value(CONTROL)?;
    let value = op.map_or(Value::Nil, Value::Function);
    Ok(push::call_void(&control, "install", vec![value])?)
}

pub(crate) fn install_cputime(lua: &Lua) -> mlua::Result<()> {
    let Value::Table(control) = lua.named_registry_value(CONTROL)? else {
        return Ok(());
    };
    let pandoc = push::get_table(&lua.globals(), "pandoc")?;
    let system = push::get_table(&pandoc, "system")?;
    Ok(push::set_value(
        &system,
        "cputime",
        push::get_value(&control, "cputime")?,
    )?)
}

/// Flushes and closes each open file of the scripts, while the operation
/// function of the conversion still works.
pub(crate) fn close_all(lua: &Lua) -> mlua::Result<()> {
    let control: Table = lua.named_registry_value(CONTROL)?;
    Ok(push::call_void(&control, "close_all", Vec::new())?)
}
