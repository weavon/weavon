/* C bridge functions for weavon-lua:
 * - true C closures (`weavon_c_wrap`, `weavon_c_slot_wrap`) that preserve Lua
 *   caller frames across tail calls and throw arbitrary Lua error values
 *   (strings or `PandocError` userdata) directly via `lua_error`
 * - `weavon_make_pcall_traced` with exact Pandoc/HsLua traceback filtering
 * - `weavon_make_getmetatable` preserving Lua argument-error locations on tail calls
 * - `weavon_make_getenv` preserving Lua `os.getenv` error names inside `with_environment`
 *
 * Licensed under MIT OR Apache-2.0 (original Weavon code).
 */

#include "lua.h"
#include "lauxlib.h"
#include "weavon_poll.h"
#include <stdlib.h>
#include <string.h>
#if !defined(_WIN32)
#include <pwd.h>
#include <unistd.h>
#endif

static int weavon_c_dispatch(lua_State *L) {
  int nargs = lua_gettop(L);
  int nfixed = (int)lua_tointeger(L, lua_upvalueindex(1));
  int i;
  int top;
  luaL_checkstack(L, nfixed + nargs + 2, "too many arguments");
  lua_pushvalue(L, lua_upvalueindex(2));
  for (i = 0; i < nfixed; i++) {
    lua_pushvalue(L, lua_upvalueindex(3 + i));
  }
  for (i = 1; i <= nargs; i++) {
    lua_pushvalue(L, i);
  }
  lua_call(L, nfixed + nargs, LUA_MULTRET);
  top = lua_gettop(L);
  if (top > nargs && lua_toboolean(L, nargs + 1)) {
    return top - (nargs + 1);
  }
  if (top > nargs + 1) {
    lua_pushvalue(L, nargs + 2);
  } else {
    lua_pushliteral(L, "internal error: missing error value");
  }
  return lua_error(L);
}

int weavon_c_wrap(lua_State *L) {
  int total = lua_gettop(L);
  int nfixed;
  luaL_checktype(L, 1, LUA_TFUNCTION);
  nfixed = total - 1;
  if (nfixed > 16) {
    return luaL_error(L, "too many fixed arguments");
  }
  lua_pushinteger(L, nfixed);
  lua_insert(L, 1);
  lua_pushcclosure(L, weavon_c_dispatch, nfixed + 2);
  return 1;
}

static int weavon_c_slot_dispatch(lua_State *L) {
  int nargs = lua_gettop(L);
  int nfixed = (int)lua_tointeger(L, lua_upvalueindex(1));
  int i;
  int top;
  luaL_checkstack(L, nfixed + nargs + 3, "too many arguments");
  lua_pushvalue(L, lua_upvalueindex(3));
  if (lua_rawget(L, lua_upvalueindex(2)) != LUA_TFUNCTION) {
    return luaL_error(L, "internal error: inactive operation");
  }
  for (i = 0; i < nfixed; i++) {
    lua_pushvalue(L, lua_upvalueindex(4 + i));
  }
  for (i = 1; i <= nargs; i++) {
    lua_pushvalue(L, i);
  }
  lua_call(L, nfixed + nargs, LUA_MULTRET);
  top = lua_gettop(L);
  if (top > nargs && lua_toboolean(L, nargs + 1)) {
    return top - (nargs + 1);
  }
  if (top > nargs + 1) {
    lua_pushvalue(L, nargs + 2);
  } else {
    lua_pushliteral(L, "internal error: missing error value");
  }
  return lua_error(L);
}

int weavon_c_slot_wrap(lua_State *L) {
  int total = lua_gettop(L);
  int nfixed;
  luaL_checktype(L, 1, LUA_TTABLE);
  luaL_checkany(L, 2);
  nfixed = total - 2;
  if (nfixed > 16) {
    return luaL_error(L, "too many fixed arguments");
  }
  lua_pushinteger(L, nfixed);
  lua_insert(L, 1);
  lua_pushcclosure(L, weavon_c_slot_dispatch, nfixed + 3);
  return 1;
}

static int weavon_raise(lua_State *L) {
  return lua_error(L);
}

/* A value of the `pandoc` module is a userdata with this header, then the Rust
 * value of `src/typed.rs`. Only `weavon_new_value` writes the address of
 * `weavon_types_key` into a block, and a script cannot write bytes into a
 * userdata, so a block with this address always holds a Rust value. */
typedef struct {
  const void *key;
  const void *metatable;
} weavon_value_header;

typedef struct {
  const char *type_name;
  size_t type_name_len;
  const void *value;
  size_t size;
} weavon_value_source;

static const char weavon_types_key = 0;

extern void weavon_drop_value_rs(void *value);

static weavon_value_header *weavon_header(lua_State *L, int idx) {
  weavon_value_header *header = (weavon_value_header *)lua_touserdata(L, idx);
  if (lua_type(L, idx) == LUA_TUSERDATA && lua_rawlen(L, idx) > sizeof(*header) &&
      header->key == &weavon_types_key) {
    return header;
  }
  return NULL;
}

/* Returns the Rust value of the userdata at `idx`, or NULL for each other
 * userdata. A script that gives the userdata a different metatable with
 * `debug.setmetatable` takes its type away. Needs one free stack slot. */
void *weavon_value(lua_State *L, int idx) {
  weavon_value_header *header = weavon_header(L, idx);
  const void *metatable = NULL;
  if (header != NULL && lua_getmetatable(L, idx)) {
    metatable = lua_topointer(L, -1);
    lua_pop(L, 1);
  }
  return metatable != NULL && metatable == header->metatable ? header + 1 : NULL;
}

/* A script can get this function with `debug.getmetatable`. Its call then does
 * nothing, because the value can still be in use. */
static int weavon_value_gc(lua_State *L) {
  if (weavon_called_by_gc(L)) {
    weavon_value_header *header = weavon_header(L, 1);
    if (header != NULL) {
      weavon_drop_value_rs(header + 1);
    }
  }
  lua_pushboolean(L, 1);
  return 1;
}

/* Completes the metatables of the table at index 1, which has the type names
 * as keys, and keeps the table for `weavon_new_value`. */
int weavon_seal_types(lua_State *L) {
  luaL_checktype(L, 1, LUA_TTABLE);
  lua_settop(L, 1);
  lua_pushnil(L);
  while (lua_next(L, 1) != 0) {
    lua_pushcfunction(L, weavon_value_gc);
    lua_setfield(L, 3, "__gc");
    lua_pushboolean(L, 0);
    lua_setfield(L, 3, "__metatable");
    lua_pushvalue(L, 2);
    lua_setfield(L, 3, "__name");
    lua_settop(L, 2);
  }
  lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_types_key);
  return 0;
}

/* Moves the Rust value of the `weavon_value_source` at index 1 into a new
 * userdata. No error can occur after the copy, so the caller still owns the
 * value when this function raises an error. */
int weavon_new_value(lua_State *L) {
  const weavon_value_source *source = (const weavon_value_source *)lua_touserdata(L, 1);
  weavon_value_header *header;
  if (lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_types_key) == LUA_TTABLE) {
    lua_pushlstring(L, source->type_name, source->type_name_len);
    lua_rawget(L, 2);
  }
  if (lua_type(L, -1) != LUA_TTABLE) {
    return luaL_error(L, "internal error: no type of an object");
  }
  header = (weavon_value_header *)lua_newuserdatauv(L, sizeof(*header) + source->size, 1);
  memcpy(header + 1, source->value, source->size);
  header->metatable = lua_topointer(L, -2);
  header->key = &weavon_types_key;
  lua_insert(L, -2);
  lua_setmetatable(L, -2);
  return 1;
}

/* The user value of a userdata of this crate is its caching table. */
static int weavon_push_cache(lua_State *L, int object) {
  if (weavon_value(L, object) == NULL) {
    return 0;
  }
  if (lua_getiuservalue(L, object, 1) != LUA_TTABLE) {
    lua_pop(L, 1);
    return 0;
  }
  return 1;
}

static void weavon_ensure_cache(lua_State *L) {
  if (!weavon_push_cache(L, 1)) {
    lua_createtable(L, 0, 1);
    lua_pushvalue(L, -1);
    if (weavon_value(L, 1) == NULL || !lua_setiuservalue(L, 1, 1)) {
      luaL_typeerror(L, 1, "pandoc object");
    }
  }
}

static void weavon_follow_path(lua_State *L, int path, lua_Integer count) {
  lua_Integer i;
  for (i = 1; i <= count && !lua_isnil(L, -1); i++) {
    lua_rawgeti(L, path, i);
    lua_gettable(L, -2);
    lua_remove(L, -2);
  }
}

static int weavon_object_index(lua_State *L) {
  enum { GETTERS = 1, ALIASES, METHODS, CONVERT };
  int changed = 0;
  lua_settop(L, 2);
  if (weavon_push_cache(L, 1)) {
    lua_pushvalue(L, 2);
    if (lua_rawget(L, 3) != LUA_TNIL) {
      return 1;
    }
    changed = lua_next(L, 3) != 0;
    lua_settop(L, 2);
  }
  lua_pushvalue(L, 2);
  if (lua_rawget(L, lua_upvalueindex(GETTERS)) != LUA_TNIL) {
    lua_settop(L, 2);
    lua_pushvalue(L, lua_upvalueindex(CONVERT));
    lua_pushvalue(L, 1);
    lua_pushvalue(L, 2);
    lua_pushboolean(L, changed);
    lua_call(L, 3, 1);
    if (!lua_isnil(L, 3)) {
      weavon_ensure_cache(L);
      lua_pushvalue(L, 2);
      lua_pushvalue(L, 3);
      lua_rawset(L, 4);
      lua_settop(L, 3);
    }
    return 1;
  }
  lua_settop(L, 2);
  lua_pushvalue(L, 2);
  if (lua_rawget(L, lua_upvalueindex(ALIASES)) == LUA_TTABLE) {
    lua_pushvalue(L, 1);
    weavon_follow_path(L, 3, luaL_len(L, 3));
    return 1;
  }
  lua_pushvalue(L, 2);
  lua_rawget(L, lua_upvalueindex(METHODS));
  return 1;
}

static int weavon_object_newindex(lua_State *L) {
  enum { SETTERS = 1, ALIASES, READ_ONLY };
  lua_settop(L, 3);
  lua_pushvalue(L, 2);
  if (lua_rawget(L, lua_upvalueindex(ALIASES)) == LUA_TTABLE) {
    lua_Integer last = luaL_len(L, 4);
    lua_pushvalue(L, 1);
    weavon_follow_path(L, 4, last - 1);
    lua_rawgeti(L, 4, last);
    lua_pushvalue(L, 3);
    lua_settable(L, 5);
    return 0;
  }
  lua_pushvalue(L, 2);
  if (lua_rawget(L, lua_upvalueindex(SETTERS)) != LUA_TNIL) {
    weavon_ensure_cache(L);
    lua_pushvalue(L, 2);
    lua_pushvalue(L, 3);
    lua_rawset(L, -3);
    return 0;
  }
  lua_pushvalue(L, 2);
  if (lua_rawget(L, lua_upvalueindex(READ_ONLY)) != LUA_TNIL) {
    /* The traceback of Pandoc shows the frame of `__newindex` for this error.
     * A direct `lua_error` here does not show that frame. */
    lua_pushcfunction(L, weavon_raise);
    lua_pushfstring(L, "'%s' is a read-only property.", lua_tostring(L, 2));
    lua_call(L, 1, 0);
  }
  lua_pushliteral(L, "Cannot set unknown property.");
  return lua_error(L);
}

int weavon_make_object_access(lua_State *L) {
  int i;
  for (i = 1; i <= 5; i++) {
    luaL_checktype(L, i, i <= 4 ? LUA_TTABLE : LUA_TFUNCTION);
  }
  lua_settop(L, 6);
  luaL_checktype(L, 6, LUA_TTABLE);
  lua_pushvalue(L, 1);
  lua_pushvalue(L, 3);
  lua_pushvalue(L, 4);
  lua_pushvalue(L, 5);
  lua_pushcclosure(L, weavon_object_index, 4);
  lua_pushvalue(L, 2);
  lua_pushvalue(L, 3);
  lua_pushvalue(L, 6);
  lua_pushcclosure(L, weavon_object_newindex, 3);
  return 2;
}

static int weavon_push_fields(lua_State *L) {
  if (lua_type(L, -1) == LUA_TTABLE) {
    lua_pushvalue(L, -1);
    return 1;
  }
  if (weavon_push_cache(L, lua_gettop(L))) {
    lua_pushnil(L);
    if (lua_next(L, -2) != 0) {
      lua_pop(L, 2);
      return 1;
    }
    lua_pop(L, 1);
  }
  return 0;
}

static int weavon_has_converter(lua_State *L) {
  int upvalue, found = 0;
  if (lua_getmetatable(L, -1)) {
    for (upvalue = 1; upvalue <= 2 && !found; upvalue++) {
      lua_pushvalue(L, lua_upvalueindex(upvalue));
      found = lua_rawget(L, -2) != LUA_TNIL;
      lua_pop(L, 1);
    }
    lua_pop(L, 1);
  }
  return found;
}

#define WEAVON_SHALLOW_DEPTH 8

/* Finds the objects with changed properties inside the caching table at index
 * 1. Upvalues: the names of the two converter metamethods. Returns
 * - nil when there is none, or when a table has a converter;
 * - false when each one occurs one time and at most `WEAVON_SHALLOW_DEPTH` deep;
 * - true when they are nested deeper than the number at index 2;
 * - a list of them with the innermost first in each other case.
 * The search keeps its path on the Lua stack, as the value, its fields and the
 * current key of each level, so it uses no C stack for each level. */
static int weavon_changed_objects(lua_State *L) {
  enum { SEEN = 3, FOUND = 4, BASE = 5 };
  lua_Integer limit = luaL_checkinteger(L, 2), depth = 0, count = 0;
  int shallow = 1, listed = 0;
  luaL_checktype(L, 1, LUA_TTABLE);
  lua_settop(L, 4);
search:
  lua_pushvalue(L, 1);
  lua_pushnil(L);
  for (;;) {
    WEAVON_POLL(L);
    if (lua_next(L, -2) != 0) {
      if (!weavon_push_fields(L)) {
        lua_pop(L, 1);
        continue;
      }
      if (lua_isnil(L, SEEN)) {
        lua_createtable(L, 0, 4);
        lua_replace(L, SEEN);
      }
      lua_pushvalue(L, -2);
      if (lua_rawget(L, SEEN) != LUA_TNIL) {
        shallow = 0;
        lua_pop(L, 3);
        continue;
      }
      lua_pushvalue(L, -3);
      lua_pushboolean(L, 1);
      lua_rawset(L, SEEN);
      lua_pop(L, 1);
      if (lua_type(L, -2) == LUA_TUSERDATA) {
        if (depth >= limit) {
          lua_pushboolean(L, 1);
          return 1;
        }
        depth++;
        if (depth > WEAVON_SHALLOW_DEPTH) {
          shallow = 0;
        }
      } else if (weavon_has_converter(L)) {
        return 0;
      }
      luaL_checkstack(L, 8, "the values are nested too deep");
      lua_pushnil(L);
      continue;
    }
    if (lua_gettop(L) == BASE) {
      break;
    }
    if (lua_type(L, -2) == LUA_TUSERDATA) {
      depth--;
      count++;
      if (listed) {
        lua_pushvalue(L, -2);
        lua_rawseti(L, FOUND, count);
      }
    }
    lua_pop(L, 2);
  }
  if (count == 0) {
    return 0;
  }
  if (listed) {
    lua_pushvalue(L, FOUND);
    return 1;
  }
  if (shallow) {
    lua_pushboolean(L, 0);
    return 1;
  }
  lua_settop(L, 3);
  lua_createtable(L, (int)(count < 1024 ? count : 1024), 0);
  lua_pushnil(L);
  lua_replace(L, SEEN);
  listed = 1;
  count = 0;
  goto search;
}

int weavon_make_changed_objects(lua_State *L) {
  luaL_checktype(L, 1, LUA_TSTRING);
  luaL_checktype(L, 2, LUA_TSTRING);
  lua_settop(L, 2);
  lua_pushcclosure(L, weavon_changed_objects, 2);
  return 1;
}

/* Message handler closure (`weavon_msgh`) for direct host `lua_pcall` calls,
 * preserving exact Pandoc/HsLua traceback filtering without adding a bottom
 * `[C]: in ?` frame on the Lua call stack. */

typedef struct FrameLine {
  const char *ptr;
  size_t len;
  int is_prelude;
  int is_c_frame;
  int is_tail_marker;
} FrameLine;

static int weavon_msgh(lua_State *L) {
  size_t msg_len = 0;
  const char *msg = NULL;
  const char *tb = NULL;
  size_t tb_len = 0;
  const char *pos;
  const char *end;
  FrameLine lines[128];
  int nlines = 0;
  int level = 2;
  int i;
  int prev_dropped_prelude = 0;
  luaL_Buffer b;

  if (lua_type(L, 1) == LUA_TSTRING) {
    msg = lua_tolstring(L, 1, &msg_len);
  } else if (lua_type(L, 1) == LUA_TUSERDATA) {
    /* Unwrap mlua WrappedFailure or PandocError via Rust helper upvalue 1. */
    lua_pushvalue(L, lua_upvalueindex(1));
    lua_pushvalue(L, 1);
    lua_call(L, 1, 1);
    lua_replace(L, 1);
    msg = lua_tolstring(L, 1, &msg_len);
  } else {
    msg = luaL_tolstring(L, 1, &msg_len);
    lua_replace(L, 1);
  }
  if (msg == NULL) {
    msg = "";
    msg_len = 0;
  }

  luaL_traceback(L, L, NULL, 2);
  tb = lua_tolstring(L, -1, &tb_len);

  luaL_buffinit(L, &b);
  luaL_addlstring(&b, msg, msg_len);
  luaL_addlstring(&b, "\nstack traceback:", 17);

  /* Advance past "stack traceback:" header. */
  pos = tb;
  end = tb + tb_len;
  while (pos < end && *pos != '\n') {
    pos++;
  }
  if (pos < end && *pos == '\n') {
    pos++;
  }

  while (pos < end && nlines < 128) {
    const char *nl = (const char *)memchr(pos, '\n', (size_t)(end - pos));
    size_t len = nl ? (size_t)(nl - pos) : (size_t)(end - pos);
    FrameLine *fl = &lines[nlines++];
    fl->ptr = pos;
    fl->len = len;
    fl->is_prelude = 0;
    fl->is_c_frame = 0;
    fl->is_tail_marker = 0;

    if (len == 19 && memcmp(pos, "\t(...tail calls...)", 19) == 0) {
      fl->is_tail_marker = 1;
    } else if (len > 15 && memcmp(pos, "\t...\t(skipping ", 15) == 0) {
      int skipped = atoi(pos + 15);
      if (skipped > 0) {
        level += skipped;
      }
    } else {
      lua_Debug ar;
      if (lua_getstack(L, level, &ar)) {
        lua_getinfo(L, "S", &ar);
        if (ar.source != NULL && strcmp(ar.source, "=[weavon]") == 0) {
          fl->is_prelude = 1;
        }
      }
      if (len >= 6 && memcmp(pos, "\t[C]: ", 6) == 0) {
        fl->is_c_frame = 1;
      }
      level++;
    }

    pos = nl ? (nl + 1) : end;
  }

  for (i = 0; i < nlines; i++) {
    int next_is_prelude = (i + 1 < nlines) && lines[i + 1].is_prelude;
    int drop = lines[i].is_prelude
      || (prev_dropped_prelude && lines[i].is_tail_marker)
      || (lines[i].is_c_frame && next_is_prelude);
    prev_dropped_prelude = lines[i].is_prelude;
    if (!drop) {
      luaL_addchar(&b, '\n');
      luaL_addlstring(&b, lines[i].ptr, lines[i].len);
    }
  }
  /* If there were more than 128 lines, append any remainder verbatim. */
  if (pos < end) {
    luaL_addchar(&b, '\n');
    luaL_addlstring(&b, pos, (size_t)(end - pos));
  }

  luaL_pushresult(&b);
  return 1;
}

int weavon_make_msgh(lua_State *L) {
  luaL_checktype(L, 1, LUA_TFUNCTION);
  lua_pushvalue(L, 1);
  lua_pushcclosure(L, weavon_msgh, 1);
  return 1;
}

static int weavon_getmetatable_impl(lua_State *L) {
  luaL_checkany(L, 1);
  if (!lua_getmetatable(L, 1)) {
    lua_pushnil(L);
    return 1;
  }
  if (lua_type(L, 1) == LUA_TUSERDATA) {
    lua_pushliteral(L, "__name");
    if (lua_rawget(L, -2) == LUA_TSTRING) {
      lua_rawget(L, lua_upvalueindex(1));
      if (lua_toboolean(L, -1)) {
        lua_pushboolean(L, 1);
        return 1;
      }
      lua_pop(L, 1);
    } else {
      lua_pop(L, 1);
    }
  }
  if (luaL_getmetafield(L, 1, "__metatable") != LUA_TNIL) {
    return 1;
  }
  return 1;
}

int weavon_make_getmetatable(lua_State *L) {
  luaL_checktype(L, 1, LUA_TTABLE);
  lua_pushvalue(L, 1);
  lua_pushcclosure(L, weavon_getmetatable_impl, 1);
  return 1;
}

static int weavon_getenv_impl(lua_State *L) {
  size_t len = 0;
  luaL_checklstring(L, 1, &len);
  lua_pushvalue(L, lua_upvalueindex(1));
  lua_pushvalue(L, 1);
  lua_call(L, 1, 1);
  return 1;
}

int weavon_make_getenv(lua_State *L) {
  luaL_checktype(L, 1, LUA_TFUNCTION);
  lua_pushvalue(L, 1);
  lua_pushcclosure(L, weavon_getenv_impl, 1);
  return 1;
}

/* Resolves the current user's home directory from the OS passwd database when
 * HOME is absent from the environment (I-LUA-19). Returns the byte length
 * written (excluding the trailing NUL), or -1 if unavailable. */
int weavon_user_home(char *out, size_t cap) {
#if !defined(_WIN32)
  struct passwd pwd;
  struct passwd *res = NULL;
  char tmp[4096];
  if (getpwuid_r(getuid(), &pwd, tmp, sizeof(tmp), &res) != 0 || res == NULL || res->pw_dir == NULL) {
    return -1;
  }
  {
    size_t len = strlen(res->pw_dir);
    if (len == 0 || len + 1 > cap) {
      return -1;
    }
    memcpy(out, res->pw_dir, len + 1);
    return (int)len;
  }
#else
  (void)out;
  (void)cap;
  return -1;
#endif
}

/* Thread-local fast-path poll counter shared by Lua and LPeg C loops. */
WEAVON_TLS unsigned int weavon_poll_counter = 0;
static WEAVON_TLS int weavon_in_poll = 0;

/* Rust callbacks implemented in src/bridge.rs (never panic, never longjmp). */
extern size_t weavon_check_interrupt_rs(void *ctrl, unsigned long long steps, char *buf, size_t cap);
extern int weavon_is_stopped_rs(void *ctrl);
extern size_t weavon_stopped_message_rs(void *ctrl, char *buf, size_t cap);
extern int weavon_check_alloc_rs(void *ctrl, size_t lua_used, size_t extra_bytes);
extern void weavon_ctrl_drop_rs(void *ctrl);
extern void weavon_taint_rs(void *ctrl);

static int weavon_ctrl_key = 0;
static int weavon_ctrl_mt_key = 0;
static int weavon_files_key = 0;

static void weavon_check_finalizer_call(lua_State *L, int idx, const void *key) {
  int same = 0;
  if (weavon_called_by_gc(L) && lua_getmetatable(L, idx)) {
    lua_rawgetp(L, LUA_REGISTRYINDEX, key);
    same = lua_rawequal(L, -1, -2);
    lua_pop(L, 2);
  }
  if (!same) {
    luaL_error(L, "only the garbage collector calls this finalizer");
  }
}

static void *weavon_get_ctrl(lua_State *L) {
  void **slot;
  void *ctrl = NULL;
  if (weavon_in_poll) {
    return NULL;
  }
  weavon_in_poll = 1;
  if (lua_checkstack(L, 2)) {
    lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_ctrl_key);
    slot = (void **)lua_touserdata(L, -1);
    if (slot != NULL) {
      ctrl = *slot;
    }
    lua_pop(L, 1);
    /* 'debug.getlocal' reads a free slot below the next frame
       ('luaG_findlocal' in ldebug.c). */
    lua_pushnil(L);
    lua_pop(L, 1);
  }
  weavon_in_poll = 0;
  return ctrl;
}

static int weavon_ctrl_gc(lua_State *L) {
  void **slot;
  weavon_check_finalizer_call(L, 1, &weavon_ctrl_mt_key);
  slot = (void **)lua_touserdata(L, 1);
  if (slot != NULL && *slot != NULL) {
    void *ptr = *slot;
    *slot = NULL;
    weavon_ctrl_drop_rs(ptr);
  }
  return 0;
}

/* Stores an owned Rust VmControl pointer (passed as lightuserdata arg 1) in
 * LUA_REGISTRYINDEX under &weavon_ctrl_key with a __gc finalizer. Ownership
 * transfers only after all fallible Lua allocations succeed. */
int weavon_install_ctrl(lua_State *L) {
  void *ctrl = lua_touserdata(L, 1);
  void **slot;
  lua_createtable(L, 0, 2);
  lua_pushcfunction(L, weavon_ctrl_gc);
  lua_setfield(L, -2, "__gc");
  lua_pushboolean(L, 0);
  lua_setfield(L, -2, "__metatable");
  lua_pushvalue(L, -1);
  lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_ctrl_mt_key);
  slot = (void **)lua_newuserdatauv(L, sizeof(void *), 0);
  *slot = NULL;
  lua_insert(L, -2);
  lua_setmetatable(L, -2);
  lua_pushvalue(L, -1);
  lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_ctrl_key);
  *slot = ctrl;
  lua_pop(L, 1);
  return 0;
}

int weavon_is_stopped(lua_State *L) {
  void *ctrl = weavon_get_ctrl(L);
  if (ctrl == NULL) {
    return 0;
  }
  return weavon_is_stopped_rs(ctrl);
}

void weavon_taint(lua_State *L) {
  void *ctrl = weavon_get_ctrl(L);
  if (ctrl != NULL) {
    weavon_taint_rs(ctrl);
  }
}

void weavon_track_file(lua_State *L) {
  if (lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_files_key) == LUA_TTABLE) {
    lua_pushvalue(L, -2);
    lua_pushboolean(L, 1);
    lua_rawset(L, -3);
  }
  lua_pop(L, 1);
}

int weavon_track_files(lua_State *L) {
  lua_newtable(L);
  lua_createtable(L, 0, 1);
  lua_pushliteral(L, "k");
  lua_setfield(L, -2, "__mode");
  lua_setmetatable(L, -2);
  lua_pushvalue(L, -1);
  lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_files_key);
  return 1;
}

void weavon_throw_stopped(lua_State *L) {
  char buf[512];
  size_t len = 0;
  void *ctrl = weavon_get_ctrl(L);
  if (ctrl != NULL) {
    len = weavon_stopped_message_rs(ctrl, buf, sizeof(buf));
  }
  if (len > 0) {
    lua_pushlstring(L, buf, len);
  } else {
    lua_pushliteral(L, "the script was interrupted");
  }
  lua_error(L);
}

void weavon_charge_work(lua_State *L, unsigned int steps) {
  char buf[512];
  unsigned long long debt = weavon_take_debt(L);
  void *ctrl = weavon_get_ctrl(L);
  size_t len;
  if (ctrl == NULL) {
    return;
  }
  len = weavon_check_interrupt_rs(ctrl, steps + debt, buf, sizeof(buf));
  if (len > 0) {
    /* Uncatchable unwind is enforced by `weavon_is_stopped(L)` in
     * `ldebug.c`, `lfunc.c`, `lbaselib.c`, and `lcorolib.c`, so we never
     * touch `lua_sethook` on `L`. */
    lua_pushlstring(L, buf, len);
    lua_error(L);
  }
}

int weavon_charge_work_quiet(lua_State *L, unsigned int steps) {
  char buf[512];
  unsigned long long debt = weavon_take_debt(L);
  void *ctrl = weavon_get_ctrl(L);
  if (ctrl == NULL) {
    return 0;
  }
  return weavon_check_interrupt_rs(ctrl, steps + debt, buf, sizeof(buf)) > 0;
}

void weavon_poll_interrupt(lua_State *L) {
  weavon_charge_work(L, 1024u);
}

/* Single GC-owned capture array for LPeg (`growcap` / `getcaptures`), keeping
 * Lua's allocator in sync while freeing previous generations immediately and
 * bounding peak realloc memory (`lua_gc_bytes + old_bytes + new_bytes + host_used`)
 * against `RuntimeLimits::max_memory`. */
typedef struct WeavonCapBox {
  void *ptr;
  size_t bytes;
} WeavonCapBox;

static int weavon_capbox_mt_key = 0;

static size_t weavon_lua_gc_bytes(lua_State *L) {
  int kb = lua_gc(L, LUA_GCCOUNT, 0);
  int b = lua_gc(L, LUA_GCCOUNTB, 0);
  if (kb < 0) {
    kb = 0;
  }
  if (b < 0) {
    b = 0;
  }
  return (size_t)kb * 1024u + (size_t)b;
}

static int weavon_capbox_gc(lua_State *L) {
  WeavonCapBox *box;
  weavon_check_finalizer_call(L, 1, &weavon_capbox_mt_key);
  box = (WeavonCapBox *)lua_touserdata(L, 1);
  if (box != NULL && box->ptr != NULL) {
    void *ud = NULL;
    lua_Alloc allocf = lua_getallocf(L, &ud);
    if (allocf != NULL) {
      allocf(ud, box->ptr, box->bytes, 0);
    }
    box->ptr = NULL;
    box->bytes = 0;
  }
  return 0;
}

static void weavon_push_capbox_mt(lua_State *L) {
  if (lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_capbox_mt_key) != LUA_TTABLE) {
    lua_pop(L, 1);
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, weavon_capbox_gc);
    lua_setfield(L, -2, "__gc");
    lua_pushboolean(L, 0);
    lua_setfield(L, -2, "__metatable");
    lua_pushvalue(L, -1);
    lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_capbox_mt_key);
  }
}

void *weavon_lpeg_growcap(
    lua_State *L,
    void *capture,
    size_t old_copy_bytes,
    size_t new_bytes,
    int caplist_idx
) {
  void *ctrl = weavon_get_ctrl(L);
  void *ud = NULL;
  lua_Alloc allocf = lua_getallocf(L, &ud);
  int is_box = (lua_type(L, caplist_idx) == LUA_TUSERDATA);
  WeavonCapBox *box = is_box ? (WeavonCapBox *)lua_touserdata(L, caplist_idx) : NULL;
  size_t old_box_bytes = (box != NULL) ? box->bytes : 0u;
  void *new_ptr = NULL;

  if (allocf == NULL) {
    luaL_error(L, "not enough memory");
  }
  if (ctrl != NULL) {
    size_t lua_used = weavon_lua_gc_bytes(L) + old_box_bytes;
    if (!weavon_check_alloc_rs(ctrl, lua_used, new_bytes)) {
      lua_gc(L, LUA_GCCOLLECT, 0);
      lua_gc(L, LUA_GCCOLLECT, 0);
      lua_used = weavon_lua_gc_bytes(L) + old_box_bytes;
      if (!weavon_check_alloc_rs(ctrl, lua_used, new_bytes)) {
        luaL_error(L, "not enough memory");
      }
    }
  }

  if (box != NULL) {
    new_ptr = allocf(ud, box->ptr, box->bytes, new_bytes);
    if (new_ptr == NULL) {
      lua_gc(L, LUA_GCCOLLECT, 0);
      lua_gc(L, LUA_GCCOLLECT, 0);
      if (ctrl != NULL
          && !weavon_check_alloc_rs(ctrl, weavon_lua_gc_bytes(L) + box->bytes, new_bytes)) {
        luaL_error(L, "not enough memory");
      }
      new_ptr = allocf(ud, box->ptr, box->bytes, new_bytes);
      if (new_ptr == NULL) {
        luaL_error(L, "not enough memory");
      }
    }
    box->ptr = new_ptr;
    box->bytes = new_bytes;
    return new_ptr;
  }

  luaL_checkstack(L, 4, "stack overflow");
  box = (WeavonCapBox *)lua_newuserdatauv(L, sizeof(WeavonCapBox), 0);
  box->ptr = NULL;
  box->bytes = 0;
  weavon_push_capbox_mt(L);
  lua_setmetatable(L, -2);
  lua_replace(L, caplist_idx);

  new_ptr = allocf(ud, NULL, 0, new_bytes);
  if (new_ptr == NULL) {
    lua_gc(L, LUA_GCCOLLECT, 0);
    lua_gc(L, LUA_GCCOLLECT, 0);
    if (ctrl != NULL && !weavon_check_alloc_rs(ctrl, weavon_lua_gc_bytes(L), new_bytes)) {
      luaL_error(L, "not enough memory");
    }
    new_ptr = allocf(ud, NULL, 0, new_bytes);
    if (new_ptr == NULL) {
      luaL_error(L, "not enough memory");
    }
  }
  if (old_copy_bytes > 0) {
    memcpy(new_ptr, capture, old_copy_bytes);
  }
  box->ptr = new_ptr;
  box->bytes = new_bytes;
  return new_ptr;
}

void *weavon_lpeg_caplist(lua_State *L, int caplist_idx) {
  if (lua_type(L, caplist_idx) == LUA_TUSERDATA) {
    WeavonCapBox *box = (WeavonCapBox *)lua_touserdata(L, caplist_idx);
    return (box != NULL) ? box->ptr : NULL;
  }
  return lua_touserdata(L, caplist_idx);
}

void weavon_lpeg_caplist_free(lua_State *L, int caplist_idx) {
  if (lua_type(L, caplist_idx) == LUA_TUSERDATA) {
    WeavonCapBox *box = (WeavonCapBox *)lua_touserdata(L, caplist_idx);
    if (box != NULL && box->ptr != NULL) {
      void *ud = NULL;
      lua_Alloc allocf = lua_getallocf(L, &ud);
      if (allocf != NULL) {
        allocf(ud, box->ptr, box->bytes, 0);
      }
      box->ptr = NULL;
      box->bytes = 0;
    }
  }
}
