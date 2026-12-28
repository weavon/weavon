//! The module `pandoc.path`.
//!
//! A port of `HsLua.Module.Path` of `hslua-module-path` 1.2.0 (MIT) and of
//! the POSIX and Windows rules of `System.FilePath` of `filepath` 1.5.4.0
//! (BSD-3-Clause), which that module calls. The rules are in the module `rules`.

use mlua::Value;
use weavon_core::search_path::{Platform, split_search_path};

use crate::construct::Call;
use crate::peek::{Peek, PeekError, is_none_or_nil};
use crate::push;

pub(crate) mod rules;
#[cfg(test)]
mod tests;

/// Runs the function `name` of `pandoc.path`.
pub(crate) fn call(call: &Call, name: &str) -> Peek<Vec<Value>> {
    let cx = call.cx;
    let lua = cx.lua;
    let platform = Platform::current();
    let path = |index: usize, parameter: &str| call.text(index, parameter);
    let text = |value: &str| -> Peek<Vec<Value>> { push::one(push::text(lua, value)?) };
    let list = |items: Vec<String>| -> Peek<Vec<Value>> {
        let table = lua.create_table_with_capacity(items.len(), 0)?;
        for (index, item) in items.iter().enumerate() {
            if index.is_multiple_of(1024) {
                crate::runtime::charge_host_work(lua, 1024)?;
            }
            push::raw_set_index(&table, index + 1, push::text(lua, item)?)?;
        }
        push::one(Value::Table(table))
    };
    match name {
        "join" => {
            let parts = call.required(0, "filepaths", |v| cx.list(v, |item| cx.text(item)))?;
            let total: usize = parts.iter().map(|part| part.len().saturating_add(1)).sum();
            crate::runtime::charge_host_work(lua, (total as u64).max(1))?;
            crate::tree::check_can_alloc_lua(lua, total.saturating_mul(2))?;
            return text(&rules::join_path(platform, &parts));
        }
        "make_relative" => {
            let target = path(0, "path")?;
            let root = path(1, "root")?;
            let total = target.len().saturating_add(root.len());
            crate::runtime::charge_host_work(lua, (total as u64).max(1))?;
            crate::tree::check_can_alloc_lua(lua, total.saturating_mul(2))?;
            let unsafe_mode = call.argument(2);
            let unsafe_mode =
                !is_none_or_nil(&unsafe_mode) && !matches!(unsafe_mode, Value::Boolean(false));
            return text(&if unsafe_mode {
                rules::make_relative_unsafe(platform, &root, &target)
            } else {
                rules::make_relative(platform, &root, &target)
            });
        }
        "split_search_path" => {
            let search = path(0, "search_path")?;
            let sep = if platform == Platform::Windows {
                b';'
            } else {
                b':'
            };
            let count = search
                .bytes()
                .filter(|&b| b == sep)
                .count()
                .saturating_add(1);
            crate::runtime::charge_host_work(
                lua,
                (search.len() as u64)
                    .saturating_add((count as u64).saturating_mul(8))
                    .max(1),
            )?;
            crate::tree::check_can_alloc_lua(
                lua,
                count
                    .saturating_mul(96)
                    .saturating_add(search.len().saturating_mul(2)),
            )?;
            return list(split_search_path(&search, platform));
        }
        _ => {}
    }
    let file = path(0, "filepath")?;
    crate::runtime::charge_host_work(lua, (file.len() as u64).max(1))?;
    match name {
        "directory" => text(&rules::take_directory(platform, &file)),
        "filename" => text(rules::take_file_name(platform, &file)),
        "is_absolute" | "is_relative" => push::one(Value::Boolean(
            rules::is_absolute(platform, &file) == (name == "is_absolute"),
        )),
        "normalize" => {
            crate::tree::check_can_alloc_lua(lua, file.len().saturating_mul(2))?;
            text(&rules::normalise(platform, &file))
        }
        "split" => {
            let count = file
                .bytes()
                .filter(|&b| b == b'/' || b == b'\\')
                .count()
                .saturating_add(1);
            crate::runtime::charge_host_work(lua, (count as u64).saturating_mul(8))?;
            crate::tree::check_can_alloc_lua(
                lua,
                count
                    .saturating_mul(96)
                    .saturating_add(file.len().saturating_mul(2)),
            )?;
            list(rules::split_directories(platform, &file))
        }
        "split_extension" => {
            let (base, extension) = rules::split_extension(platform, &file);
            Ok(vec![push::text(lua, base)?, push::text(lua, extension)?])
        }
        "add_extension" => {
            let ext = path(1, "extension")?;
            crate::tree::check_can_alloc_lua(
                lua,
                file.len().saturating_add(ext.len()).saturating_mul(2),
            )?;
            text(&rules::add_extension(platform, &file, &ext))
        }
        "combine" => {
            let other = path(1, "filepath")?;
            crate::tree::check_can_alloc_lua(
                lua,
                file.len().saturating_add(other.len()).saturating_mul(2),
            )?;
            text(&rules::combine(platform, &file, &other))
        }
        other => Err(PeekError::throw(weavon_ast::join_text!(
            "internal error: unknown function ",
            other
        ))),
    }
}
