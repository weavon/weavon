/*
** The fields that 'build/lua.rs' adds to 'global_State'. A script with the
** 'debug' library can change the registry, so the state that the limits need is
** not in the registry.
*/


void *weavon_get_ctrl (lua_State *L) {
  return G(L)->weavon_ctrl;
}


void weavon_install_ctrl (lua_State *L, void *ctrl) {
  G(L)->weavon_ctrl = ctrl;
}
