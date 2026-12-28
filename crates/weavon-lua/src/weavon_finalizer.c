static const char weavon_finalizer_key = 0;


int weavon_refuse_finalizers (lua_State *L) {
  int i, n = lua_gettop(L);
  luaL_checktype(L, 1, LUA_TSTRING);
  lua_createtable(L, 1, n - 1);
  lua_pushvalue(L, 1);
  lua_rawseti(L, -2, 1);
  for (i = 2; i <= n; i++) {
    luaL_checktype(L, i, LUA_TTABLE);
    lua_pushvalue(L, i);
    lua_pushboolean(L, 1);
    lua_rawset(L, -3);
  }
  lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_finalizer_key);
  return 0;
}


int weavon_is_full_mode (lua_State *L) {
  int type = lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_finalizer_key);
  lua_pop(L, 1);
  return type != LUA_TTABLE;
}


static int weavon_refuses_finalizer (lua_State *L, GCObject *o, Table *mt) {
  TValue key;
  const TValue *rule;
  /* A script gives a userdata a metatable only with 'debug.setmetatable'
     ('luaB_setmetatable' in lbaselib.c takes a table), and the promise
     modes have no 'debug' library. */
  if (o->tt != LUA_VTABLE)
    return 0;
  setpvalue(&key, cast_voidp(&weavon_finalizer_key));
  rule = luaH_get(hvalue(&G(L)->l_registry), &key);
  if (!ttistable(rule))
    return 0;
  sethvalue(L, &key, mt);
  return isempty(luaH_get(hvalue(rule), &key));
}


int weavon_finalizer_message (lua_State *L, int mt) {
  int refused;
  if (lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_finalizer_key) != LUA_TTABLE) {
    lua_pop(L, 1);
    return 0;
  }
  lua_pushvalue(L, mt);
  refused = (lua_rawget(L, -2) == LUA_TNIL);
  lua_pop(L, 1);
  lua_pushliteral(L, "__gc");
  refused = (lua_rawget(L, mt) != LUA_TNIL) && refused;
  lua_pop(L, 1);
  if (!refused) {
    lua_pop(L, 1);
    return 0;
  }
  luaL_where(L, 1);
  lua_rawgeti(L, -2, 1);
  lua_concat(L, 2);
  return 1;
}


/*
** Lua marks the frame that calls a finalizer with CIST_FIN ('GCTM' in
** lgc.c).
*/
int weavon_called_by_gc (lua_State *L) {
  return L->ci->previous != NULL && (L->ci->previous->callstatus & CIST_FIN);
}


/*
** Lua makes no step of the collector while GCSTPGC is set ('GCTM' in
** lgc.c).
*/
int weavon_call_without_gc (lua_State *L, void (*f) (lua_State *L, void *ud),
                           void *ud) {
  global_State *g = G(L);
  lu_byte oldgcstp = g->gcstp;
  int status;
  g->gcstp |= GCSTPGC;
  status = luaD_pcall(L, f, ud, savestack(L, L->top.p), 0);
  g->gcstp = oldgcstp;
  return status;
}


/*
** Runs the first steps of 'luaC_freeallobjects' in lgc.c, but only for
** tables. The '__gc' of a userdata drops its Rust value, and a clone of
** 'mlua::Lua' keeps the state open after this call. So userdata
** wait for 'lua_close'. With GCSTPCLS set, Lua gives no object a new
** finalizer. The collector first ends its cycle, because a sweep pointer
** can point into 'finobj'.
*/
void weavon_close_finalizers (lua_State *L) {
  global_State *g = G(L);
  lu_byte gcstp = g->gcstp;
  int kind = g->gckind;
  GCObject **p = &g->finobj;
  GCObject **lastnext;
  luaC_changemode(L, KGC_INC);
  luaC_runtilstate(L, bitmask(GCSpause));
  g->gcstp = GCSTPCLS;
  lastnext = findlast(&g->tobefnz);
  while (*p != NULL) {
    GCObject *curr = *p;
    if (curr->tt == LUA_VTABLE) {
      *p = curr->next;
      curr->next = *lastnext;
      *lastnext = curr;
      lastnext = &curr->next;
    }
    else
      p = &curr->next;
  }
  callallpendingfinalizers(L);
  g->gcstp = gcstp;
  luaC_changemode(L, kind);
}


static GCObject *weavon_find_clibs (global_State *g) {
  static const char key[] = "_CLIBS";
  size_t len = sizeof(key) - 1;
  stringtable *tb = &g->strt;
  unsigned int h;
  TString *ts;
  if (!ttistable(&g->l_registry) || tb->size <= 0)
    return NULL;
  h = luaS_hash(key, len, g->seed);
  for (ts = tb->hash[lmod(h, tb->size)]; ts != NULL; ts = ts->u.hnext) {
    if (ts->shrlen == len && memcmp(getshrstr(ts), key, len) == 0) {
      const TValue *v = luaH_getshortstr(hvalue(&g->l_registry), ts);
      return ttistable(v) ? gcvalue(v) : NULL;
    }
  }
  return NULL;
}


int weavon_has_table_finalizers (lua_State *L) {
  global_State *g = G(L);
  GCObject *clibs = weavon_find_clibs(g);
  GCObject *o;
  for (o = g->finobj; o != NULL; o = o->next) {
    if (o->tt == LUA_VTABLE && o != clibs)
      return 1;
  }
  for (o = g->tobefnz; o != NULL; o = o->next) {
    if (o->tt == LUA_VTABLE && o != clibs)
      return 1;
  }
  return 0;
}
