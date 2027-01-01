//! The process parts of `pandoc.cli.repl`: the banner and the check for a
//! terminal. The loop itself is Lua code in `cli.lua`.
//!
//! Pandoc writes the banner through its buffered standard output handle.
//! On a terminal the banner comes first. On a pipe or a file it comes at
//! the end of the run, after the text of Lua `print`, which flushes each
//! line (oracle: `printf '1\n' | pandoc lua -e 'pandoc.cli.repl()'`). So
//! the banner waits in the state until the state closes when standard
//! output is not a terminal.

use std::io::{IsTerminal, Write};

use mlua::Lua;

/// The banner of the standard Lua interpreter (`LUA_COPYRIGHT` of the
/// Lua 5.4.8 sources), which Pandoc writes at the start of `pandoc.cli.repl()`.
pub(crate) fn banner_text() -> &'static str {
    cold!("Lua 5.4.8  Copyright (C) 1994-2025 Lua.org, PUC-Rio\n")
}

/// The banner of `pandoc lua -v` and `pandoc lua -i`.
pub(crate) fn pandoc_banner_text() -> &'static str {
    cold!(
        "Lua 5.4.8  Copyright (C) 1994-2025 Lua.org, PUC-Rio\n\
     Embedded in pandoc 3.15  Copyright (C) 2006-2024 John MacFarlane\n"
    )
}

/// Marker set by `pandoc lua` when it has already emitted [`pandoc_banner_text`]
/// so the subsequent `pandoc.cli.repl()` call does not duplicate [`banner_text`].
#[derive(Debug, Default)]
pub(crate) struct SkipNextReplBanner;

/// Bytes for standard output that wait until the Lua state closes.
#[derive(Debug, Default)]
pub(crate) struct DeferredStdout(pub(crate) Vec<u8>);

impl Drop for DeferredStdout {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        let mut stdout = std::io::stdout().lock();
        // The state closes after the script, so no caller gets an error.
        let _ = stdout.write_all(&self.0);
        let _ = stdout.flush();
    }
}

/// Returns whether standard input and output are both terminals.
pub(crate) fn is_terminal() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// Writes the REPL banner using standard output's terminal state.
pub(crate) fn banner_stdout(lua: &Lua) {
    if lua.remove_app_data::<SkipNextReplBanner>().is_some() {
        return;
    }
    write_banner(lua, std::io::stdout().is_terminal(), banner_text());
}

/// Writes `text` using standard output's terminal state (immediately on a
/// terminal, or deferred until state drop on a pipe or file).
pub(crate) fn write_banner_stdout(lua: &Lua, text: &str) {
    write_banner(lua, std::io::stdout().is_terminal(), text);
}

/// Writes the banner now on a terminal, or keeps it until the state closes.
#[cfg(test)]
pub(crate) fn banner(lua: &Lua, terminal: bool) {
    write_banner(lua, terminal, banner_text());
}

fn write_banner(lua: &Lua, terminal: bool, text: &str) {
    if terminal {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(text.as_bytes());
        let _ = stdout.flush();
        return;
    }
    if let Some(mut deferred) = lua.app_data_mut::<DeferredStdout>() {
        deferred.0.extend_from_slice(text.as_bytes());
        return;
    }
    lua.set_app_data(DeferredStdout(text.as_bytes().to_vec()));
}
