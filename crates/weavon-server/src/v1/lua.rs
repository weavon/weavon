use std::borrow::Cow;
use std::io;

use weavon_archive::media::{base64_decode, base64_encode};
use weavon_core::CompatMode;

use super::{Failure, Query, lua_source_too_large};
use crate::http::{LUA_FILTER_HEADER, Request};
use crate::routes::Scope;
use crate::{
    MAX_LUA_FILTER_BYTES, MAX_LUA_INSTRUCTIONS, MAX_LUA_MEMORY_BYTES, ServerConfig, ServerLimits,
};

pub(crate) fn lua_limits(
    mut limits: ServerLimits,
    config: &ServerConfig,
) -> io::Result<ServerLimits> {
    limits.max_lua_filter_bytes = limits.max_lua_filter_bytes.min(MAX_LUA_FILTER_BYTES);
    limits.max_lua_instructions = limits.max_lua_instructions.min(MAX_LUA_INSTRUCTIONS);
    limits.max_lua_memory_bytes = limits.max_lua_memory_bytes.min(MAX_LUA_MEMORY_BYTES);
    if cfg!(feature = "lua") && config.compat.is_native() {
        let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
        if limits.max_lua_memory_bytes == 0
            && (config.allow_inline_lua_filters || !config.lua_filters.is_empty())
        {
            return Err(invalid(cold!(
                "The Lua memory limit must be greater than zero."
            )));
        }
        for (name, source) in &config.lua_filters {
            if name.trim().is_empty() {
                return Err(invalid(cold!("A registered Lua filter must have a name.")));
            }
            if source.len() > limits.max_lua_filter_bytes {
                return Err(invalid(cold!(
                    "A registered Lua filter exceeds the source byte limit."
                )));
            }
        }
    }
    Ok(limits)
}

pub(super) fn source<'a>(
    request: &Request,
    query: &Query,
    scope: &Scope<'a>,
    mode: CompatMode,
) -> Result<Option<Cow<'a, str>>, Failure> {
    let name = query.get("lua_filter");
    let mut headers = request.headers(LUA_FILTER_HEADER);
    let inline = headers.next();
    if name.is_none() && inline.is_none() {
        return Ok(None);
    }
    if !mode.is_native() {
        return Err(Failure::bad(cold!("Lua filters require native mode.")));
    }
    if (name.is_some() && inline.is_some()) || headers.next().is_some() {
        return Err(Failure::bad(cold!("Specify only one Lua filter.")));
    }
    if inline.is_some() && !scope.config.allow_inline_lua_filters {
        return Err(Failure::new(
            403,
            cold!("This server does not permit inline Lua filters."),
        ));
    }
    if !cfg!(feature = "lua") {
        return Err(Failure::bad(cold!(
            "This server build does not support Lua filters."
        )));
    }
    if let Some(name) = name {
        return scope
            .config
            .lua_filters
            .get(name)
            .map(|source| Some(Cow::Borrowed(source.as_str())))
            .ok_or_else(|| Failure::bad(cold!("The Lua filter name is unknown.")));
    }
    let source = decode_source(
        inline.unwrap_or_default(),
        scope.limits.max_lua_filter_bytes,
    )?;
    Ok(Some(Cow::Owned(source)))
}

fn decode_source(encoded: &str, max_bytes: usize) -> Result<String, Failure> {
    let too_large = || Failure::bad(lua_source_too_large());
    let invalid = || Failure::bad(cold!("The Lua filter header must contain standard Base64."));
    if encoded.len() > max_bytes.div_ceil(3) * 4 {
        return Err(too_large());
    }
    let bytes = base64_decode(encoded).ok_or_else(invalid)?;
    if base64_encode(&bytes) != encoded {
        return Err(invalid());
    }
    if bytes.len() > max_bytes {
        return Err(too_large());
    }
    String::from_utf8(bytes)
        .map_err(|_| Failure::bad(cold!("The Lua filter source must be UTF-8.")))
}

#[cfg(feature = "lua")]
mod run;

#[cfg(feature = "lua")]
pub(super) use run::{apply, convert};
