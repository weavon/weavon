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
        let mut values = Vec::with_capacity(items.len());
        for item in &items {
            values.push(push::text(lua, item)?);
        }
        push::one(Value::Table(push::seq(lua, values)?))
    };
    match name {
        "join" => {
            let parts = call.required(0, "filepaths", |v| cx.list(v, |item| cx.text(item)))?;
            return text(&rules::join_path(platform, &parts));
        }
        "make_relative" => {
            let target = path(0, "path")?;
            let root = path(1, "root")?;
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
            return list(split_search_path(&search, platform));
        }
        _ => {}
    }
    let file = path(0, "filepath")?;
    match name {
        "directory" => text(&rules::take_directory(platform, &file)),
        "filename" => text(rules::take_file_name(platform, &file)),
        "is_absolute" | "is_relative" => push::one(Value::Boolean(
            rules::is_absolute(platform, &file) == (name == "is_absolute"),
        )),
        "normalize" => text(&rules::normalise(platform, &file)),
        "split" => list(rules::split_directories(platform, &file)),
        "split_extension" => {
            let (base, extension) = rules::split_extension(platform, &file);
            Ok(vec![push::text(lua, base)?, push::text(lua, extension)?])
        }
        "add_extension" => text(&rules::add_extension(
            platform,
            &file,
            &path(1, "extension")?,
        )),
        "combine" => text(&rules::combine(platform, &file, &path(1, "filepath")?)),
        other => Err(PeekError::throw(weavon_ast::join_text!(
            "internal error: unknown function ",
            other
        ))),
    }
}
