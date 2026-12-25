/*
** The fields that 'build/lua.rs' adds to 'global_State'. A script with the
** 'debug' library can change the registry and each slot of a stack, so the
** state that the limits and a running match need is in neither of them.
*/

#include "lpeg/weavon_lpeg.h"


void *weavon_get_ctrl (lua_State *L) {
  return G(L)->weavon_ctrl;
}


void weavon_install_ctrl (lua_State *L, void *ctrl) {
  G(L)->weavon_ctrl = ctrl;
}


static void weavon_mark_matches (global_State *g) {
  const WeavonLpegMatch *m;
  for (m = g->weavon_match; m != NULL; m = m->outer) {
    markobject(g, cast(GCObject *, m->code));
    markobject(g, cast(GCObject *, m->subject));
    markobject(g, cast(GCObject *, m->ktable));
  }
}


WeavonLpegMatch *weavon_lpeg_running (lua_State *L) {
  return G(L)->weavon_match;
}


void *weavon_lpeg_object (lua_State *L, int idx) {
  return gcvalue(index2value(L, idx));
}


int weavon_lpeg_getvalue (lua_State *L, int key) {
  Table *ktable = gco2t(cast(GCObject *, G(L)->weavon_match->ktable));
  return finishrawget(L, luaH_getint(ktable, key));
}


static void weavon_free_array (lua_State *L, WeavonLpegArray *a) {
  if (a->bytes != 0)
    luaM_free_(L, a->items, a->bytes);
}


/*
** Calls 'f' with 'm' as the running match. An error of 'f' passes through
** with its value. The message handler of the error already ran.
*/
void weavon_lpeg_run (lua_State *L, WeavonLpegMatch *m,
                      void (*f) (lua_State *L, void *ud), void *ud) {
  global_State *g = G(L);
  int status;
  m->captures.bytes = m->stack.bytes = 0;
  m->outer = g->weavon_match;
  g->weavon_match = m;
  status = luaD_rawrunprotected(L, f, ud);
  g->weavon_match = m->outer;
  weavon_free_array(L, &m->captures);
  weavon_free_array(L, &m->stack);
  if (status != LUA_OK)
    luaD_throw(L, status);
}


static void *weavon_try_grow (lua_State *L, const WeavonLpegArray *a,
                              size_t bytes) {
  global_State *g = G(L);
  if (!weavon_check_alloc_rs(g->weavon_ctrl, gettotalbytes(g), bytes))
    return NULL;
  return luaM_realloc_(L, a->bytes != 0 ? a->items : NULL, a->bytes, bytes);
}


/*
** Gives 'a' a heap block of 'bytes' bytes and keeps its first 'used' bytes.
*/
void *weavon_lpeg_grow (lua_State *L, WeavonLpegArray *a, size_t used,
                        size_t bytes) {
  void *items = weavon_try_grow(L, a, bytes);
  if (items == NULL) {
    /* the first collection runs the finalizers, and the second one frees
       their objects */
    lua_gc(L, LUA_GCCOLLECT, 0);
    lua_gc(L, LUA_GCCOLLECT, 0);
    items = weavon_try_grow(L, a, bytes);
    if (items == NULL)
      luaL_error(L, "not enough memory");
  }
  if (a->bytes == 0)
    memcpy(items, a->items, used);
  a->items = items;
  a->bytes = bytes;
  return items;
}
