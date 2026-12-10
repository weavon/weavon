//! Per-thread pool of Lua states for batch and watch conversions.
//!
//! Each `mlua::Lua` state is `!Send`, so pooling lives strictly in thread-local
//! storage. Callers opt in per worker thread via [`enable_thread_pool`]. When
//! enabled, [`apply_pooled`] caches a [`LuaRuntime`] + compiled filter chunk
//! keyed by `(filter content hash, path, mode, compat_mode, limits, max_depth,
//! sandbox)`. Between documents, the pool performs a full reset of globals,
//! built-in and Pandoc metatables, `package.loaded`, registry entries, open
//! files, `PANDOC_STATE`, option tables, GC state, and instruction/time/memory
//! counters. Any state that fails, stops on a limit, or is tainted is evicted.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::marker::PhantomData;

use mlua::{Function, Table, Value};
use weavon_ast::Pandoc;
use weavon_core::Context;
use weavon_core::shared::sha256;

use crate::filter::{self, FilterEnvironment, Globals, LuaFilter};
use crate::module;
use crate::peek::{Cx, Peek, PeekError};
use crate::runtime::{LuaRuntime, Mode, RuntimeLimits};
use crate::walk::{apply_fully, check_document};

/// Maximum number of cached Lua states retained per worker thread.
const MAX_CACHED_STATES: usize = 16;

/// Registry key holding the compiled filter chunk for a pooled state.
const POOL_CHUNK: &str = "weavon.pool.chunk";

/// Registry key holding the snapshot/reset control function for a pooled state.
const POOL_RESET: &str = "weavon.pool.reset";

/// Lua helper that snapshots baseline globals, standard tables, metatables,
/// `package.loaded`, and registry keys, wraps open-file/hook entry points in
/// full mode, and returns a `reset()` function that restores every snapshotted
/// structure and reports whether the state remains healthy for reuse.
const POOL_CONTROL_LUA: &str = r###"
local native, chunk, full_mode, sample_objects = ...

local raw_next = next
local raw_type = type
local raw_rawget = rawget
local raw_rawset = rawset
local raw_getmt = getmetatable
local raw_setmt = setmetatable
local raw_pcall = pcall
local raw_select = select
local raw_collectgarbage = collectgarbage
local raw_G = _G

local raw_dbg_getmt = full_mode and debug and debug.getmetatable or nil
local raw_dbg_setmt = full_mode and debug and debug.setmetatable or nil
local raw_dbg_getreg = full_mode and debug and debug.getregistry or nil
local raw_dbg_getup = full_mode and debug and debug.getupvalue or nil
local raw_dbg_sethook = full_mode and debug and debug.sethook or nil
local raw_io_open = full_mode and io and io.open or nil
local raw_io_tmpfile = full_mode and io and io.tmpfile or nil
local raw_io_popen = full_mode and io and io.popen or nil
local raw_io_type = full_mode and io and io.type or nil
local raw_io_close = full_mode and io and io.close or nil
local raw_io_input = full_mode and io and io.input or nil
local raw_io_output = full_mode and io and io.output or nil
local raw_os_setlocale = full_mode and os and os.setlocale or nil

local orig_stdin = raw_io_input and raw_io_input() or nil
local orig_stdout = raw_io_output and raw_io_output() or nil

local tainted = false
local tracked_files = {}

if full_mode and io then
  local function track_file(f, ...)
    if f ~= nil and raw_io_type(f) == "file" then
      tracked_files[f] = true
    end
    return f, ...
  end
  if raw_io_open then
    io.open = function(...)
      return track_file(raw_io_open(...))
    end
  end
  if raw_io_tmpfile then
    io.tmpfile = function(...)
      return track_file(raw_io_tmpfile(...))
    end
  end
  if raw_io_popen then
    io.popen = function(...)
      return track_file(raw_io_popen(...))
    end
  end
  if raw_io_input then
    io.input = function(...)
      if raw_select("#", ...) > 0 then
        local arg = raw_select(1, ...)
        local res = raw_io_input(...)
        if raw_type(arg) == "string" and res ~= nil and raw_io_type(res) == "file" then
          tracked_files[res] = true
        end
        return res
      end
      return raw_io_input()
    end
  end
  if raw_io_output then
    io.output = function(...)
      if raw_select("#", ...) > 0 then
        local arg = raw_select(1, ...)
        local res = raw_io_output(...)
        if raw_type(arg) == "string" and res ~= nil and raw_io_type(res) == "file" then
          tracked_files[res] = true
        end
        return res
      end
      return raw_io_output()
    end
  end
end

if full_mode and debug and raw_dbg_sethook then
  debug.sethook = function(...)
    tainted = true
    return raw_dbg_sethook(...)
  end
end
if full_mode and os and raw_os_setlocale then
  os.setlocale = function(...)
    if raw_select("#", ...) > 0 and raw_select(1, ...) ~= nil then
      tainted = true
    end
    return raw_os_setlocale(...)
  end
end

local snapshots = {}
local snapshot_order = {}
local skipped_tables = {}
skipped_tables[native] = true

local DYNAMIC_GLOBALS = {
  FORMAT = true,
  PANDOC_SCRIPT_FILE = true,
  PANDOC_STATE = true,
  PANDOC_READER_OPTIONS = true,
  PANDOC_WRITER_OPTIONS = true,
  PANDOC_VERSION = true,
  PANDOC_API_VERSION = true,
}

local function get_mt(v)
  if raw_dbg_getmt then return raw_dbg_getmt(v) end
  return raw_getmt(v)
end

local function set_mt(t, mt)
  if raw_dbg_setmt then
    raw_dbg_setmt(t, mt)
  else
    raw_setmt(t, mt)
  end
end

local function snapshot_table(t, skip_keys)
  if raw_type(t) ~= "table" or snapshots[t] or skipped_tables[t] then
    return
  end
  local entries = {}
  local mt = get_mt(t)
  snapshots[t] = { entries = entries, mt = mt }
  snapshot_order[#snapshot_order + 1] = t
  for k, v in raw_next, t do
    if not (skip_keys and skip_keys[k]) then
      entries[k] = v
    end
  end
  for k, v in raw_next, entries do
    if raw_type(k) == "table" then snapshot_table(k, nil) end
    if raw_type(v) == "table" then snapshot_table(v, nil) end
  end
  if raw_type(mt) == "table" then
    snapshot_table(mt, nil)
  end
end

snapshot_table(raw_G, DYNAMIC_GLOBALS)

local str_mt = get_mt("")
if raw_type(str_mt) == "table" then
  snapshot_table(str_mt, nil)
end

if raw_type(native.metatables) == "table" then
  for _, mt in raw_next, native.metatables do
    if raw_type(mt) == "table" then snapshot_table(mt, nil) end
  end
end
if raw_type(native.typed) == "table" then
  for _, mt in raw_next, native.typed do
    if raw_type(mt) == "table" then snapshot_table(mt, nil) end
  end
end
if raw_type(native.metamethods) == "table" then
  snapshot_table(native.metamethods, nil)
end
if raw_type(native.sources_mt) == "table" then
  snapshot_table(native.sources_mt, nil)
end

local dummy_fn = function() end
local main_thread = coroutine and coroutine.running and coroutine.running() or nil
local orig_prim_mts = nil
if raw_dbg_getmt then
  orig_prim_mts = {
    nil_mt = raw_dbg_getmt(nil),
    bool_mt = raw_dbg_getmt(true),
    num_mt = raw_dbg_getmt(0),
    str_mt = raw_dbg_getmt(""),
    fn_mt = raw_dbg_getmt(dummy_fn),
    thread_mt = main_thread and raw_dbg_getmt(main_thread) or nil,
  }
end

local orig_reg_keys = nil
if raw_dbg_getreg then
  local reg = raw_dbg_getreg()
  orig_reg_keys = {}
  for k, v in raw_next, reg do
    -- Never record or touch integer keys (luaL_ref / mlua handle slots) or
    -- lightuserdata keys (mlua internal pointers).
    if raw_type(k) ~= "number" and raw_type(k) ~= "userdata" then
      orig_reg_keys[k] = v
      if raw_type(k) == "string" and k ~= "weavon.sandbox"
          and raw_type(v) == "table" and v ~= native and v ~= raw_G then
        snapshot_table(v, nil)
      end
    end
  end
end

-- Snapshot userdata metatables directly via sample objects (AST nodes, options).
if raw_dbg_getmt and raw_type(sample_objects) == "table" then
  for i = 1, #sample_objects do
    local mt = raw_dbg_getmt(sample_objects[i])
    if raw_type(mt) == "table" then
      snapshot_table(mt, nil)
    end
  end
end

local function restore_table(t, snap)
  local entries = snap.entries
  local to_remove = {}
  for k in raw_next, t do
    if entries[k] == nil then
      to_remove[#to_remove + 1] = k
    end
  end
  for i = 1, #to_remove do
    raw_rawset(t, to_remove[i], nil)
  end
  for k, v in raw_next, entries do
    if raw_rawget(t, k) ~= v then
      raw_rawset(t, k, v)
    end
  end
  if get_mt(t) ~= snap.mt then
    local ok = raw_pcall(set_mt, t, snap.mt)
    if not ok then
      tainted = true
    end
  end
end

local function reset()
  -- 1. Restore default stdin/stdout and close any files left open by the filter.
  if full_mode and io then
    if raw_io_input and orig_stdin then
      raw_pcall(raw_io_input, orig_stdin)
    end
    if raw_io_output and orig_stdout then
      raw_pcall(raw_io_output, orig_stdout)
    end
    local to_close = {}
    for f in raw_next, tracked_files do
      to_close[#to_close + 1] = f
      tracked_files[f] = nil
    end
    for i = 1, #to_close do
      local f = to_close[i]
      if raw_io_type and raw_io_type(f) == "file" then
        raw_pcall(raw_io_close, f)
      end
    end
  end

  -- If the state is already tainted (e.g. debug.sethook or os.setlocale was called),
  -- skip mutating the registry and evict the VM immediately.
  if tainted then
    return false
  end

  -- 2. Verify chunk _ENV upvalue was not tampered with.
  if raw_dbg_getup and chunk then
    local name, env = raw_dbg_getup(chunk, 1)
    if name == "_ENV" and env ~= raw_G then
      tainted = true
    end
  end

  -- 3. Restore all snapshotted tables (_G, pandoc.*, package.loaded, metatables, FILE*, etc.).
  for i = 1, #snapshot_order do
    local t = snapshot_order[i]
    restore_table(t, snapshots[t])
  end

  -- 4. Restore primitive metatables in full mode.
  if raw_dbg_setmt and orig_prim_mts then
    raw_dbg_setmt(nil, orig_prim_mts.nil_mt)
    raw_dbg_setmt(true, orig_prim_mts.bool_mt)
    raw_dbg_setmt(0, orig_prim_mts.num_mt)
    raw_dbg_setmt("", orig_prim_mts.str_mt)
    raw_dbg_setmt(dummy_fn, orig_prim_mts.fn_mt)
    if main_thread then
      raw_dbg_setmt(main_thread, orig_prim_mts.thread_mt)
    end
  end

  -- 5. Clean any filter-added non-internal registry entries (never touch integer
  --    luaL_ref slots, mlua lightuserdata pointers, or Lua C-library internals).
  if raw_dbg_getreg and orig_reg_keys then
    local reg = raw_dbg_getreg()
    local to_remove = {}
    for k in raw_next, reg do
      if raw_type(k) ~= "number" and raw_type(k) ~= "userdata"
          and orig_reg_keys[k] == nil
          and k ~= "_HOOKKEY" and k ~= "_CLIBS"
          and k ~= "weavon.pool.chunk" and k ~= "weavon.pool.reset" then
        to_remove[#to_remove + 1] = k
      end
    end
    for i = 1, #to_remove do
      raw_rawset(reg, to_remove[i], nil)
    end
    for k, v in raw_next, orig_reg_keys do
      if raw_rawget(reg, k) ~= v then
        raw_rawset(reg, k, v)
      end
    end
  end

  -- 6. Ensure garbage collector is running in default incremental mode.
  raw_pcall(raw_collectgarbage, "restart")
  raw_pcall(raw_collectgarbage, "incremental")

  return not tainted
end

return reset
"###;

/// Pool hit, miss, eviction, and occupancy counts for the current thread.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolStats {
    /// Cached states reused across documents.
    pub hits: u64,
    /// Fresh states created because no matching cached state existed.
    pub misses: u64,
    /// States discarded because of an error, limit stop, bad state, or capacity.
    pub evictions: u64,
    /// States currently held in this thread's pool.
    pub cached: usize,
}

/// Cache key identifying a reusable Lua filter state.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    content_hash: [u8; 32],
    source_len: usize,
    path: String,
    mode: Mode,
    compat_mode: u8,
    limits: RuntimeLimits,
    max_depth: usize,
    sandbox: bool,
    loader_guard: Option<[u8; 32]>,
}

impl PoolKey {
    fn from_run(
        filter: &LuaFilter,
        environment: &FilterEnvironment,
        context: &Context,
        limits: RuntimeLimits,
    ) -> Self {
        let compat_mode = u8::from(context.compat_mode().is_native());
        Self {
            content_hash: sha256(filter.source),
            source_len: filter.source.len(),
            path: filter.path.to_owned(),
            mode: environment.mode,
            compat_mode,
            limits,
            max_depth: context.limits.max_nesting_depth,
            sandbox: environment.sandbox,
            loader_guard: environment
                .loader_guard
                .as_ref()
                .map(crate::guard::LoaderGuard::identity),
        }
    }
}

struct PooledState {
    key: PoolKey,
    runtime: LuaRuntime,
}

#[derive(Default)]
struct ThreadPool {
    active_depth: usize,
    entries: VecDeque<PooledState>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl ThreadPool {
    fn take(&mut self, key: &PoolKey) -> Option<PooledState> {
        let pos = self.entries.iter().position(|entry| &entry.key == key)?;
        self.hits += 1;
        self.entries.remove(pos)
    }

    fn put(&mut self, state: PooledState) {
        if self.active_depth == 0 {
            return;
        }
        if self.entries.len() >= MAX_CACHED_STATES {
            self.entries.pop_front();
            self.evictions += 1;
        }
        self.entries.push_back(state);
    }

    fn record_miss(&mut self) {
        self.misses += 1;
    }

    fn record_eviction(&mut self) {
        self.evictions += 1;
    }

    fn stats(&self) -> PoolStats {
        PoolStats {
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
            cached: self.entries.len(),
        }
    }
}

thread_local! {
    static POOL: RefCell<ThreadPool> = RefCell::new(ThreadPool::default());
}

/// Scope guard that enables Lua VM pooling on the current thread until dropped.
///
/// The guard is `!Send` so it stays tied to the thread that created it. Guards
/// may be nested; cached states are cleared when the outermost guard drops.
pub struct ThreadPoolGuard {
    _not_send: PhantomData<*const ()>,
}

impl Drop for ThreadPoolGuard {
    fn drop(&mut self) {
        POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            pool.active_depth = pool.active_depth.saturating_sub(1);
            if pool.active_depth == 0 {
                pool.entries.clear();
            }
        });
    }
}

/// Enables the thread-local Lua state pool on the current thread.
pub fn enable_thread_pool() -> ThreadPoolGuard {
    POOL.with(|pool| {
        pool.borrow_mut().active_depth += 1;
    });
    ThreadPoolGuard {
        _not_send: PhantomData,
    }
}

/// Returns `true` when the current thread has an active Lua state pool.
pub(crate) fn is_enabled() -> bool {
    POOL.with(|pool| pool.borrow().active_depth > 0)
}

/// Returns pool statistics for the current thread.
pub fn pool_stats() -> PoolStats {
    POOL.with(|pool| pool.borrow().stats())
}

/// Resets the current thread's pool hit/miss/eviction counters.
pub fn reset_pool_stats() {
    POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        pool.hits = 0;
        pool.misses = 0;
        pool.evictions = 0;
    });
}

/// Applies `filter` to `doc` using the current thread's Lua state pool.
pub(crate) fn apply_pooled(
    doc: &mut Pandoc,
    filter: &LuaFilter,
    environment: &FilterEnvironment,
    globals: Globals,
    context: &mut Context,
) -> Peek<()> {
    let runtime_limits = filter::effective_limits(environment, &context.limits);
    let key = PoolKey::from_run(filter, environment, context, runtime_limits);

    let (state, reused) = match POOL.with(|pool| pool.borrow_mut().take(&key)) {
        Some(state) => (state, true),
        None => {
            POOL.with(|pool| pool.borrow_mut().record_miss());
            let state = create_pooled_state(key, filter, environment, globals)?;
            (state, false)
        }
    };

    if reused {
        filter::set_globals(
            state.runtime.lua(),
            globals,
            environment,
            state.key.max_depth,
        )?;
    }

    let run_result = filter::in_scope(&state.runtime, environment, context, |cx| {
        check_document(cx, doc)?;
        let mut sdoc = crate::tree::SPandoc::from_ast(cx.lua, doc)?;
        let chunk: Function = cx.lua.named_registry_value(POOL_CHUNK)?;
        let filters = filter::run_chunk(cx, chunk, cx.lua.globals())?;
        for item in filters {
            apply_fully(cx, &item, &mut sdoc)?;
        }
        *doc = sdoc.to_ast();
        Ok(())
    });

    if run_result.is_ok() && reset_pooled_state(&state) {
        POOL.with(|pool| pool.borrow_mut().put(state));
    } else {
        POOL.with(|pool| pool.borrow_mut().record_eviction());
    }

    run_result
}

/// Builds a fresh [`PooledState`], installs the `pandoc` module, pre-compiles
/// the filter chunk, and snapshots all baseline state for clean resets.
fn create_pooled_state(
    key: PoolKey,
    filter: &LuaFilter,
    environment: &FilterEnvironment,
    globals: Globals,
) -> Peek<PooledState> {
    let runtime = LuaRuntime::with_limits(key.mode, key.limits)
        .map_err(|error| PeekError::throw(error.to_string()))?;
    let lua = runtime.lua();
    module::install(lua, key.max_depth)?;
    filter::install_guard(lua, environment)?;
    // Set globals once before snapshotting so ReaderOptions / WriterOptions
    // userdata metatables exist and can be snapshotted directly.
    filter::set_globals(lua, globals, environment, key.max_depth)?;

    let mut samples = crate::object::sample_objects(lua)?;
    let g = lua.globals();
    if let Ok(ro) = g.raw_get::<Value>("PANDOC_READER_OPTIONS")
        && !matches!(ro, Value::Nil)
    {
        samples.push(ro);
    }
    if let Ok(wo) = g.raw_get::<Value>("PANDOC_WRITER_OPTIONS")
        && !matches!(wo, Value::Nil)
    {
        samples.push(wo);
    }
    let sample_table = lua.create_sequence_from(samples)?;

    let cx = Cx {
        lua,
        max_depth: key.max_depth,
    };
    let chunk = filter::load_chunk(&cx, filter.path, filter.source, key.mode)?;
    lua.set_named_registry_value(POOL_CHUNK, chunk.clone())?;

    let native: Table = lua.named_registry_value(module::NATIVE)?;
    let reset_fn: Function = lua
        .load(POOL_CONTROL_LUA)
        .set_name("=[weavon pool]")
        .call((native, chunk, key.mode == Mode::Full, sample_table))?;
    lua.set_named_registry_value(POOL_RESET, reset_fn)?;

    // Reset limits so the setup/snapshot instructions do not count against doc 1.
    runtime.reset_limits(key.limits)?;
    Ok(PooledState { key, runtime })
}

/// Resets `state` after a successful document run. Returns `true` if the state
/// is completely clean and safe to return to the pool, or `false` if it must
/// be evicted.
fn reset_pooled_state(state: &PooledState) -> bool {
    if state.runtime.is_stopped() {
        return false;
    }
    let lua = state.runtime.lua();
    // Run the internal reset without letting reset instructions trip the user budget.
    if state
        .runtime
        .reset_limits(RuntimeLimits {
            max_instructions: None,
            max_memory: state.key.limits.max_memory,
        })
        .is_err()
    {
        return false;
    }
    let healthy = match lua.named_registry_value::<Function>(POOL_RESET) {
        Ok(reset_fn) => matches!(reset_fn.call::<Value>(()), Ok(Value::Boolean(true))),
        Err(_) => false,
    };
    if !healthy {
        return false;
    }
    if module::reset_runtime_state(lua).is_err() {
        return false;
    }
    if lua.gc_collect().is_err() {
        return false;
    }
    if state.runtime.reset_limits(state.key.limits).is_err() {
        return false;
    }
    !state.runtime.is_stopped()
}
