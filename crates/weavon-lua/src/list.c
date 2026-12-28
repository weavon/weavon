/* These are C functions, as in Pandoc. The standard library writes the position
 * of the caller and the name of a C function into an argument error, and `debug`
 * shows the kind of a function. Each function sets the number of its arguments,
 * so an absent argument shows as `nil`, as in Pandoc. Each loop polls, because
 * the instruction count of Lua does not see a loop in C.
 *
 * Licensed under MIT OR Apache-2.0 (original Weavon code).
 */

#include "lua.h"
#include "lauxlib.h"
#include "weavon_poll.h"

int weavon_finalizer_message(lua_State *L, int mt);
int weavon_is_full_mode(lua_State *L);

static const char weavon_list_key = 0;

static void check_table(lua_State *L, int arg) {
  luaL_checktype(L, arg, LUA_TTABLE);
}

static void check_callable(lua_State *L, int arg) {
  if (lua_type(L, arg) != LUA_TFUNCTION) {
    if (luaL_getmetafield(L, arg, "__call") == LUA_TNIL) {
      luaL_typeerror(L, arg, "function");
    }
    lua_pop(L, 1);
  }
}

static lua_Unsigned start_index(lua_State *L, int arg, lua_Integer len) {
  lua_Integer pos = luaL_optinteger(L, arg, 1);
  if (pos >= 0) {
    return (lua_Unsigned)pos;
  }
  return len <= 0 || pos < -len ? 0 : (lua_Unsigned)(len + pos + 1);
}

static void set_checked_metatable(lua_State *L) {
  if (weavon_finalizer_message(L, lua_gettop(L))) {
    lua_error(L);
  }
  lua_setmetatable(L, -2);
}

static void copy_metatable(lua_State *L, int from) {
  if (lua_getmetatable(L, from)) {
    set_checked_metatable(L);
  }
}

/* A counter of this type passes LUA_MAXINTEGER without an overflow. */
static lua_Unsigned item_count(lua_Integer len) {
  return len > 0 ? (lua_Unsigned)len : 0;
}

static void append(lua_State *L, int to, lua_Integer len, int from, lua_Unsigned count) {
  lua_Unsigned i;
  for (i = 1; i <= count; i++) {
    WEAVON_POLL(L);
    lua_geti(L, from, (lua_Integer)i);
    lua_seti(L, to, (lua_Integer)((lua_Unsigned)len + i));
  }
}

static void call_with_item(lua_State *L, lua_Unsigned i) {
  WEAVON_POLL(L);
  lua_pushvalue(L, 2);
  lua_geti(L, 1, (lua_Integer)i);
  lua_pushinteger(L, (lua_Integer)i);
  lua_call(L, 2, 1);
}

/* `Mode::Full` replaces a protected metatable, as Pandoc does. */
static void check_unprotected(lua_State *L, int table) {
  if (luaL_getmetafield(L, table, "__metatable") != LUA_TNIL) {
    if (!weavon_is_full_mode(L)) {
      luaL_error(L, "cannot change a protected metatable");
    }
    lua_pop(L, 1);
  }
}

static int list_new(lua_State *L) {
  lua_settop(L, 4);
  if (!lua_isnil(L, 1)) {
    check_table(L, 1);
  }
  if (lua_isnil(L, 2)) {
    lua_newtable(L);
  } else if (lua_isfunction(L, 2)) {
    lua_Unsigned i;
    lua_newtable(L);
    for (i = 1;; i++) {
      WEAVON_POLL(L);
      lua_pushvalue(L, 2);
      lua_pushvalue(L, 3);
      lua_pushvalue(L, 4);
      lua_call(L, 2, 1);
      if (lua_isnil(L, -1)) {
        lua_pop(L, 1);
        break;
      }
      lua_copy(L, -1, 4);
      lua_rawseti(L, 5, (lua_Integer)i);
    }
  } else {
    check_table(L, 2);
    check_unprotected(L, 2);
    lua_pushvalue(L, 2);
  }
  lua_pushvalue(L, 1);
  if (lua_isnil(L, 1)) {
    lua_setmetatable(L, -2);
  } else {
    set_checked_metatable(L);
  }
  return 1;
}

static int list_at(lua_State *L) {
  lua_Integer len, i;
  lua_settop(L, 3);
  i = luaL_checkinteger(L, 2);
  len = luaL_len(L, 1);
  if (len > 0 && i >= -len && i <= len && lua_istable(L, 1)) {
    if (lua_rawgeti(L, 1, i < 0 ? len + i + 1 : i) != LUA_TNIL) {
      return 1;
    }
  }
  lua_settop(L, 3);
  return 1;
}

static int list_clone(lua_State *L) {
  lua_settop(L, 1);
  check_table(L, 1);
  lua_newtable(L);
  copy_metatable(L, 1);
  append(L, 2, 0, 1, item_count(luaL_len(L, 1)));
  return 1;
}

static int list_concat(lua_State *L) {
  lua_Integer len;
  lua_Unsigned count;
  lua_settop(L, 2);
  check_table(L, 1);
  check_table(L, 2);
  lua_newtable(L);
  copy_metatable(L, 1);
  len = luaL_len(L, 1);
  count = item_count(luaL_len(L, 2));
  append(L, 3, 0, 1, item_count(len));
  append(L, 3, len, 2, count);
  return 1;
}

static int list_eq(lua_State *L) {
  lua_Integer len;
  lua_Unsigned i, count;
  int equal;
  lua_settop(L, 2);
  if (!lua_getmetatable(L, 1) || !lua_getmetatable(L, 2) || !lua_rawequal(L, 3, 4)) {
    lua_pushboolean(L, 0);
    return 1;
  }
  len = luaL_len(L, 1);
  equal = len == luaL_len(L, 2);
  count = item_count(len);
  for (i = 1; equal && i <= count; i++) {
    WEAVON_POLL(L);
    lua_geti(L, 1, (lua_Integer)i);
    lua_geti(L, 2, (lua_Integer)i);
    equal = lua_compare(L, -2, -1, LUA_OPEQ);
    lua_pop(L, 2);
  }
  lua_pushboolean(L, equal);
  return 1;
}

static int list_extend(lua_State *L) {
  lua_Integer len;
  lua_settop(L, 2);
  check_table(L, 1);
  check_table(L, 2);
  len = luaL_len(L, 1);
  append(L, 1, len, 2, item_count(luaL_len(L, 2)));
  lua_settop(L, 1);
  return 1;
}

static int list_filter(lua_State *L) {
  lua_Integer kept = 0;
  lua_Unsigned i, count;
  lua_settop(L, 2);
  check_table(L, 1);
  check_callable(L, 2);
  count = item_count(luaL_len(L, 1));
  lua_newtable(L);
  if (!lua_getmetatable(L, 1)) {
    lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_list_key);
  }
  set_checked_metatable(L);
  for (i = 1; i <= count; i++) {
    call_with_item(L, i);
    if (lua_toboolean(L, -1)) {
      lua_geti(L, 1, (lua_Integer)i);
      lua_seti(L, 3, ++kept);
    }
    lua_pop(L, 1);
  }
  return 1;
}

static int list_find(lua_State *L) {
  lua_Integer len;
  lua_Unsigned i;
  lua_settop(L, 3);
  check_table(L, 1);
  len = luaL_len(L, 1);
  for (i = start_index(L, 3, len); len >= 0 && i <= (lua_Unsigned)len; i++) {
    WEAVON_POLL(L);
    lua_geti(L, 1, (lua_Integer)i);
    if (lua_compare(L, 2, -1, LUA_OPEQ)) {
      lua_pushinteger(L, (lua_Integer)i);
      return 2;
    }
    lua_pop(L, 1);
  }
  lua_pushnil(L);
  return 1;
}

static int list_find_if(lua_State *L) {
  lua_Integer len;
  lua_Unsigned i;
  lua_settop(L, 3);
  check_table(L, 1);
  check_callable(L, 2);
  len = luaL_len(L, 1);
  for (i = start_index(L, 3, len); len >= 0 && i <= (lua_Unsigned)len; i++) {
    call_with_item(L, i);
    if (lua_toboolean(L, -1)) {
      lua_geti(L, 1, (lua_Integer)i);
      lua_pushinteger(L, (lua_Integer)i);
      return 2;
    }
    lua_pop(L, 1);
  }
  lua_pushnil(L);
  return 1;
}

static int list_includes(lua_State *L) {
  lua_settop(L, 3);
  lua_pushcfunction(L, list_find);
  lua_insert(L, 1);
  lua_call(L, 3, 1);
  lua_pushboolean(L, lua_toboolean(L, -1));
  return 1;
}

static int next_item(lua_State *L) {
  lua_Integer i = lua_tointeger(L, lua_upvalueindex(2));
  lua_Integer step = lua_tointeger(L, lua_upvalueindex(3));
  lua_geti(L, lua_upvalueindex(1), i);
  lua_pushinteger(L, (lua_Integer)((lua_Unsigned)i + (lua_Unsigned)step));
  lua_replace(L, lua_upvalueindex(2));
  return 1;
}

static int list_iter(lua_State *L) {
  lua_Integer len, step, start;
  lua_settop(L, 3);
  check_table(L, 1);
  step = luaL_optinteger(L, 2, 1);
  len = luaL_len(L, 1);
  start = luaL_optinteger(L, 3, step > 0 || len <= 0 ? 1 : len);
  if (step == 0) {
    lua_pushliteral(L, "List.iter: step size must not be 0");
    return lua_error(L);
  }
  lua_settop(L, 1);
  lua_pushinteger(L, start);
  lua_pushinteger(L, step);
  lua_pushcclosure(L, next_item, 3);
  return 1;
}

static int list_map(lua_State *L) {
  lua_Unsigned i, count;
  lua_settop(L, 2);
  check_table(L, 1);
  check_callable(L, 2);
  count = item_count(luaL_len(L, 1));
  lua_newtable(L);
  lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_list_key);
  set_checked_metatable(L);
  for (i = 1; i <= count; i++) {
    call_with_item(L, i);
    lua_seti(L, 3, (lua_Integer)i);
  }
  return 1;
}

static int list_tostring(lua_State *L) {
  lua_Unsigned i, count;
  luaL_Buffer text;
  lua_settop(L, 1);
  count = item_count(luaL_len(L, 1));
  luaL_buffinit(L, &text);
  if (luaL_getmetafield(L, 1, "__name") != LUA_TNIL) {
    luaL_tolstring(L, -1, NULL);
    lua_remove(L, -2);
    luaL_addvalue(&text);
    luaL_addchar(&text, ' ');
  }
  luaL_addchar(&text, '{');
  for (i = 1; i <= count; i++) {
    WEAVON_POLL(L);
    if (i > 1) {
      luaL_addstring(&text, ", ");
    }
    lua_geti(L, 1, (lua_Integer)i);
    luaL_tolstring(L, -1, NULL);
    lua_remove(L, -2);
    luaL_addvalue(&text);
  }
  luaL_addchar(&text, '}');
  luaL_pushresult(&text);
  return 1;
}

static const luaL_Reg list_functions[] = {
  {"__concat", list_concat},
  {"__eq", list_eq},
  {"__tostring", list_tostring},
  {"at", list_at},
  {"clone", list_clone},
  {"extend", list_extend},
  {"filter", list_filter},
  {"find", list_find},
  {"find_if", list_find_if},
  {"includes", list_includes},
  {"iter", list_iter},
  {"map", list_map},
  {"new", list_new},
  {NULL, NULL}
};

/* Puts the list functions into the table at index 1. When the argument at
 * index 2 is true, the table is `pandoc.List`, the metatable of the lists
 * that `map` makes. */
int weavon_set_list_functions(lua_State *L) {
  check_table(L, 1);
  if (lua_toboolean(L, 2)) {
    lua_pushvalue(L, 1);
    lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_list_key);
    /* `luaL_argerror` finds the name `pandoc.List.find` in this table. */
    luaL_getsubtable(L, LUA_REGISTRYINDEX, LUA_LOADED_TABLE);
    lua_pushvalue(L, 1);
    lua_setfield(L, -2, "pandoc.List");
  }
  lua_settop(L, 1);
  luaL_setfuncs(L, list_functions, 0);
  return 1;
}
