static const char weavon_hooks_key = 0;
static const char weavon_host_hook_key = 0;


#define WEAVON_MARKS(name) \
  static int weavon_db_##name (lua_State *L) { \
    weavon_taint(L); \
    return db_##name(L); \
  }

WEAVON_MARKS(debug)
WEAVON_MARKS(getuservalue)
WEAVON_MARKS(getlocal)
WEAVON_MARKS(getregistry)
WEAVON_MARKS(getmetatable)
WEAVON_MARKS(getupvalue)
WEAVON_MARKS(upvaluejoin)
WEAVON_MARKS(upvalueid)
WEAVON_MARKS(setuservalue)
WEAVON_MARKS(setlocal)
WEAVON_MARKS(setmetatable)
WEAVON_MARKS(setcstacklimit)


static int weavon_db_getinfo (lua_State *L) {
  int arg;
  getthread(L, &arg);
  if (strchr(luaL_optstring(L, arg + 2, "flnSrtu"), 'f') != NULL)
    weavon_taint(L);
  return db_getinfo(L);
}


/*
** `mlua` reads upvalue 1 of a Rust function with no type check
** ('call_callback' in `src/state/raw.rs` of mlua).
*/
static int weavon_db_setupvalue (lua_State *L) {
  weavon_taint(L);
  luaL_checkany(L, 3);
  if (lua_iscfunction(L, 1)
      && lua_getupvalue(L, 1, (int)luaL_checkinteger(L, 2)) != NULL)
    return luaL_argerror(L, 1, "Lua function expected");
  return db_setupvalue(L);
}


#define WEAVON_SCRIPT_HOOK_UV 1

typedef struct WeavonHook {
  const void *key;
  lua_Hook host;
  int hostmask;
  int hostcount;
  int mask;
  int count;
  int pending;
  unsigned int sets;
} WeavonHook;


static void weavon_chain_hook (lua_State *L, lua_Debug *ar);


static WeavonHook *weavon_new_record (lua_State *L, int uservalues) {
  WeavonHook *h = (WeavonHook *)lua_newuserdatauv(L, sizeof(WeavonHook), uservalues);
  memset(h, 0, sizeof(WeavonHook));
  h->key = &weavon_hooks_key;
  return h;
}


static const WeavonHook *weavon_push_host_record (lua_State *L) {
  lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_host_hook_key);
  return (const WeavonHook *)weavon_tagged(L, -1, &weavon_hooks_key);
}


/*
** 'lua_newthread' copies the hook of the creator thread, so a new thread
** can have 'weavon_chain_hook' and no record.
*/
static WeavonHook *weavon_hook_record (lua_State *L, lua_State *L1,
                                       int create) {
  WeavonHook *h;
  int table;
  if (lua_rawgetp(L, LUA_REGISTRYINDEX, &weavon_hooks_key) != LUA_TTABLE) {
    lua_pop(L, 1);
    lua_newtable(L);
    lua_pushliteral(L, "k");
    lua_setfield(L, -2, "__mode");
    lua_pushvalue(L, -1);
    lua_setmetatable(L, -2);
    lua_pushvalue(L, -1);
    lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_hooks_key);
  }
  table = lua_gettop(L);
  checkstack(L, L1, 1);
  lua_pushthread(L1);
  lua_xmove(L1, L, 1);
  lua_rawget(L, table);
  h = (WeavonHook *)weavon_tagged(L, -1, &weavon_hooks_key);
  if (h == NULL && create) {
    lua_pop(L, 1);
    h = weavon_new_record(L, 1);
    if (lua_gethook(L1) == weavon_chain_hook) {
      const WeavonHook *host = weavon_push_host_record(L);
      if (host != NULL) {
        h->host = host->host;
        h->hostmask = host->hostmask;
        h->hostcount = host->hostcount;
      }
      lua_pop(L, 1);
    }
    checkstack(L, L1, 1);
    lua_pushthread(L1);
    lua_xmove(L1, L, 1);
    lua_pushvalue(L, -2);
    lua_rawset(L, table);
  }
  lua_remove(L, table);
  return h;
}


static void weavon_save_host (lua_State *L, const WeavonHook *h) {
  WeavonHook *host = weavon_new_record(L, 0);
  host->host = h->host;
  host->hostmask = h->hostmask;
  host->hostcount = h->hostcount;
  lua_rawsetp(L, LUA_REGISTRYINDEX, &weavon_host_hook_key);
}


static int weavon_event_mask (int event) {
  return event == LUA_HOOKTAILCALL ? LUA_MASKCALL : (1 << event);
}


/*
** A copy of 'hookf' of ldblib.c. Lua turns hooks off in a hook, so the
** hook of the host could not stop an endless script hook. 'luaD_pcall'
** sets 'allowhook' again after an error.
*/
static void weavon_script_hook (lua_State *L, lua_Debug *ar, int record) {
  static const char *const hooknames[] =
    {"call", "return", "line", "count", "tail call"};
  int oldpc = L->oldpc;
  if (lua_getiuservalue(L, record, WEAVON_SCRIPT_HOOK_UV) != LUA_TFUNCTION) {
    lua_pop(L, 1);
    return;
  }
  lua_pushstring(L, hooknames[(int)ar->event]);
  if (ar->currentline >= 0)
    lua_pushinteger(L, ar->currentline);
  else
    lua_pushnil(L);
  L->allowhook = 1;
  lua_call(L, 2, 0);
  L->allowhook = 0;
  L->oldpc = oldpc;
}


static int weavon_in_script_hook (lua_State *L) {
  CallInfo *ci;
  for (ci = L->ci->previous; ci != NULL; ci = ci->previous)
    if (ci->callstatus & CIST_HOOKED)
      return 1;
  return 0;
}


static int weavon_full_script_counts (WeavonHook *stored) {
  int calls = 0;
  stored->pending += stored->hostcount;
  while (stored->pending >= stored->count) {
    stored->pending -= stored->count;
    calls++;
  }
  return calls;
}


static void weavon_chain_hook (lua_State *L, lua_Debug *ar) {
  int top = lua_gettop(L);
  int bit = weavon_event_mask(ar->event);
  int calls = 0;
  unsigned int sets = 0;
  lua_Hook host = NULL;
  WeavonHook *stored = weavon_hook_record(L, L, 0);
  if (stored == NULL) {
    const WeavonHook *record = weavon_push_host_record(L);
    if (record != NULL && (record->hostmask & bit))
      host = record->host;
  }
  else {
    sets = stored->sets;
    if (stored->hostmask & bit)
      host = stored->host;
    if (weavon_in_script_hook(L))
      calls = 0;
    else if (ar->event != LUA_HOOKCOUNT)
      calls = (stored->mask & bit) ? 1 : 0;
    else if (!(stored->mask & LUA_MASKCOUNT))
      calls = 0;
    else if (!(stored->hostmask & LUA_MASKCOUNT))
      calls = 1;
    else
      calls = weavon_full_script_counts(stored);
  }
  lua_settop(L, top);
  if (host != NULL)
    host(L, ar);
  /* 'lua_sethook' starts the count again. */
  for (; calls > 0; calls--) {
    stored = weavon_hook_record(L, L, 0);
    if (stored == NULL || stored->sets != sets)
      break;
    weavon_script_hook(L, ar, lua_gettop(L));
    lua_settop(L, top);
  }
  lua_settop(L, top);
}


/* 'lua_sethook' starts the count again. */
static void weavon_set_hook (lua_State *L1, lua_Hook hook, int mask,
                             int count, int hostmask) {
  int left = L1->hookcount;
  lua_sethook(L1, hook, mask, count);
  if (hostmask & LUA_MASKCOUNT)
    L1->hookcount = left;
}


static int weavon_db_sethook (lua_State *L) {
  int arg, mask = 0, count = 0;
  WeavonHook *h;
  lua_State *L1 = getthread(L, &arg);
  lua_Hook current = lua_gethook(L1);
  weavon_taint(L);
  if (!lua_isnoneornil(L, arg + 1)) {
    const char *smask = luaL_checkstring(L, arg + 2);
    luaL_checktype(L, arg + 1, LUA_TFUNCTION);
    count = (int)luaL_optinteger(L, arg + 3, 0);
    mask = makemask(smask, count);
  }
  if (current != weavon_chain_hook) {
    if (mask == 0)
      return 0;
    h = weavon_hook_record(L, L1, 1);
    h->host = current;
    h->hostmask = lua_gethookmask(L1);
    h->hostcount = lua_gethookcount(L1);
    weavon_save_host(L, h);
  }
  else
    h = weavon_hook_record(L, L1, 1);
  h->sets++;
  if (mask == 0) {
    h->mask = 0;
    h->count = 0;
    lua_pushnil(L);
    lua_setiuservalue(L, -2, WEAVON_SCRIPT_HOOK_UV);
    weavon_set_hook(L1, h->host, h->hostmask, h->hostcount, h->hostmask);
    return 0;
  }
  lua_pushvalue(L, arg + 1);
  lua_setiuservalue(L, -2, WEAVON_SCRIPT_HOOK_UV);
  h->mask = mask;
  h->count = count;
  h->pending = 0;
  weavon_set_hook(L1, weavon_chain_hook, h->hostmask | mask,
                  (h->hostmask & LUA_MASKCOUNT) ? h->hostcount : count,
                  h->hostmask);
  return 0;
}


static int weavon_db_gethook (lua_State *L) {
  int arg;
  char buff[5];
  WeavonHook *h;
  lua_State *L1 = getthread(L, &arg);
  weavon_taint(L);
  if (lua_gethook(L1) != weavon_chain_hook ||
      (h = weavon_hook_record(L, L1, 0)) == NULL || h->mask == 0) {
    luaL_pushfail(L);
    return 1;
  }
  lua_getiuservalue(L, -1, WEAVON_SCRIPT_HOOK_UV);
  lua_pushstring(L, unmakemask(h->mask, buff));
  lua_pushinteger(L, h->count);
  return 3;
}
