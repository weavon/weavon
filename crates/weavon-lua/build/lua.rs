use std::path::Path;

use super::{patch_once, read_utf8_lf};

fn instrument(
    lua_dir: &Path,
    out: &Path,
    name: &str,
    patches: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut source = read_utf8_lf(&lua_dir.join(name))?;
    for (needle, replacement) in patches {
        source = patch_once(&source, name, needle, replacement)?;
    }
    let stem = name.trim_end_matches(".c");
    std::fs::write(out.join(format!("{stem}_inst.c")), source)
}

const WEAVON_CSTACK_C: &str = r#"#if defined(__OPTIMIZE__)
#define WEAVON_CSTACK_RESERVE	(128 * 1024)
#define WEAVON_CSTACK_ERRRESERVE	(64 * 1024)
#else
#define WEAVON_CSTACK_RESERVE	(512 * 1024)
#define WEAVON_CSTACK_ERRRESERVE	(256 * 1024)
#endif


int weavon_cstack_short (void) {
  char here;
  return weavon_stack_left(&here) < WEAVON_CSTACK_RESERVE;
}


/*
** Called when 'getCcalls(L)' is larger or equal to LUAI_MAXCCALLS, or when
** the C stack of the thread is short. A short stack counts as the call of
** LUAI_MAXCCALLS, so the message handler of the error has the same room
** of calls.
*/
void luaE_checkcstack (lua_State *L) {
  char here;
  if (getCcalls(L) < LUAI_MAXCCALLS)
    L->nCcalls += LUAI_MAXCCALLS - getCcalls(L);
  if (getCcalls(L) == LUAI_MAXCCALLS)
    luaG_runerror(L, "C stack overflow");
  else if (getCcalls(L) >= (LUAI_MAXCCALLS / 10 * 11) ||
           weavon_stack_left(&here) < WEAVON_CSTACK_ERRRESERVE)
    luaD_errerr(L);  /* error while handling stack error */
}
"#;

/// The state of Weavon in `global_State`. `weavon_debt.c` is the first file of
/// the unity build that includes `lstate.h`, and it is in the same folder as
/// the changed copy. So the include guard keeps the vendored file out.
const GLOBAL_STATE: (&str, &str) = (
    "  void *ud_warn;         /* auxiliary data to 'warnf' */\n",
    r#"  void *ud_warn;         /* auxiliary data to 'warnf' */
  void *weavon_ctrl;  /* the 'VmControl' of 'runtime.rs' */
  int weavon_host_steps;  /* steps between two calls of the host hook, or 0 */
  struct WeavonLpegMatch *weavon_match;  /* running matches, innermost first */
"#,
);

const INSTRUMENTED_FILES: &[(&str, &[(&str, &str)])] = &[
    (
        "lstrlib.c",
        &[
            (
                "#include \"lualib.h\"\n",
                "#include \"lualib.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "  if (start <= end)\n    lua_pushlstring(L, s + start - 1, (end - start) + 1);\n",
                "  if (start <= end) {\n    size_t sublen = (end - start) + 1;\n    if (sublen >= 4096u) {\n      size_t cost = sublen >> WEAVON_BYTE_STEP_SHIFT;\n      weavon_charge_work(L, (unsigned int)(cost > 100000000u ? 100000000u : cost));\n    }\n    lua_pushlstring(L, s + start - 1, sublen);\n  }\n",
            ),
            (
                "  for (i = 0; i < l; i++)\n    p[i] = s[l - i - 1];\n",
                "  for (i = 0; i < l; i++) {\n    WEAVON_POLL(L);\n    p[i] = s[l - i - 1];\n  }\n",
            ),
            (
                "  for (i=0; i<l; i++)\n    p[i] = tolower(uchar(s[i]));\n",
                "  for (i=0; i<l; i++) {\n    WEAVON_POLL(L);\n    p[i] = tolower(uchar(s[i]));\n  }\n",
            ),
            (
                "  for (i=0; i<l; i++)\n    p[i] = toupper(uchar(s[i]));\n",
                "  for (i=0; i<l; i++) {\n    WEAVON_POLL(L);\n    p[i] = toupper(uchar(s[i]));\n  }\n",
            ),
            (
                "    size_t totallen = (size_t)n * l + (size_t)(n - 1) * lsep;\n    luaL_Buffer b;\n",
                "    size_t totallen = (size_t)n * l + (size_t)(n - 1) * lsep;\n    luaL_Buffer b;\n    if (l > 64u && totallen >= 4096u) {\n      size_t cost = totallen >> WEAVON_BYTE_STEP_SHIFT;\n      weavon_charge_work(L, (unsigned int)(cost > 100000000u ? 100000000u : cost));\n    }\n",
            ),
            (
                "    while (n-- > 1) {  /* first n-1 copies (followed by separator) */\n",
                "    while (n-- > 1) {  /* first n-1 copies (followed by separator) */\n      WEAVON_POLL_LIGHT(L);\n",
            ),
            (
                "  for (i=0; i<n; i++)\n    lua_pushinteger(L, uchar(s[posi+i-1]));\n",
                "  for (i=0; i<n; i++) {\n    WEAVON_POLL(L);\n    lua_pushinteger(L, uchar(s[posi+i-1]));\n  }\n",
            ),
            (
                "  for (i=1; i<=n; i++) {\n    lua_Unsigned c = (lua_Unsigned)luaL_checkinteger(L, i);\n",
                "  for (i=1; i<=n; i++) {\n    WEAVON_POLL(L);\n    lua_Unsigned c = (lua_Unsigned)luaL_checkinteger(L, i);\n",
            ),
            (
                "  while (len--) {\n    if (*s == '\"' || *s == '\\\\' || *s == '\\n') {\n",
                "  while (len--) {\n    WEAVON_POLL(b->L);\n    if (*s == '\"' || *s == '\\\\' || *s == '\\n') {\n",
            ),
            (
                "  while (strfrmt < strfrmt_end) {\n    if (*strfrmt != L_ESC)\n",
                "  while (strfrmt < strfrmt_end) {\n    WEAVON_POLL(L);\n    if (*strfrmt != L_ESC)\n",
            ),
            (
                "    while (++s < ms->src_end) {\n",
                "    while (++s < ms->src_end) {\n      WEAVON_POLL(ms->L);\n",
            ),
            (
                "  while (singlematch(ms, s + i, p, ep))\n    i++;\n  /* keeps trying to match with the maximum repetitions */\n  while (i>=0) {\n",
                "  while (singlematch(ms, s + i, p, ep)) {\n    WEAVON_POLL(ms->L);\n    i++;\n  }\n  /* keeps trying to match with the maximum repetitions */\n  while (i>=0) {\n    WEAVON_POLL(ms->L);\n",
            ),
            (
                "static const char *min_expand (MatchState *ms, const char *s,\n                                 const char *p, const char *ep) {\n  for (;;) {\n",
                "static const char *min_expand (MatchState *ms, const char *s,\n                                 const char *p, const char *ep) {\n  for (;;) {\n    WEAVON_POLL(ms->L);\n",
            ),
            (
                "  init: /* using goto to optimize tail recursion */\n",
                "  init: /* using goto to optimize tail recursion */\n  WEAVON_POLL(ms->L);\n",
            ),
            (
                "static const char *lmemfind (const char *s1, size_t l1,\n                               const char *s2, size_t l2) {\n",
                "static int weavon_memeq (const char *a, const char *b, size_t n,\n                         size_t *work) {\n  size_t done = 0, block = 64;\n  while (n - done > block) {\n    if (memcmp(a + done, b + done, block) != 0) {\n      *work += done + block;\n      return 0;\n    }\n    done += block;\n    if (block < ((size_t)1 << 20))\n      block <<= 1;\n  }\n  *work += n;\n  return memcmp(a + done, b + done, n - done) == 0;\n}\n\n\nstatic const char *lmemfind (lua_State *L, const char *s1, size_t l1,\n                               const char *s2, size_t l2) {\n",
            ),
            (
                "    const char *init;  /* to search for a '*s2' inside 's1' */\n    l2--;  /* 1st char will be checked by 'memchr' */\n    l1 = l1-l2;  /* 's2' cannot be found after that */\n    while (l1 > 0 && (init = (const char *)memchr(s1, *s2, l1)) != NULL) {\n      init++;   /* 1st char is already checked */\n      if (memcmp(init, s2+1, l2) == 0)\n        return init-1;\n",
                "    const char *init;  /* to search for a '*s2' inside 's1' */\n    size_t work = 0;\n    if (l1 >= 4096u)\n      weavon_charge_work(L, (unsigned int)((l1 >> WEAVON_BYTE_STEP_SHIFT) < 100000000u\n                                           ? (l1 >> WEAVON_BYTE_STEP_SHIFT) : 100000000u));\n    l2--;  /* 1st char will be checked by 'memchr' */\n    l1 = l1-l2;  /* 's2' cannot be found after that */\n    while (l1 > 0 && (init = (const char *)memchr(s1, *s2, l1)) != NULL) {\n      int equal;\n      WEAVON_POLL(L);\n      init++;   /* 1st char is already checked */\n      equal = weavon_memeq(init, s2+1, l2, &work);\n      if (work >= 4096u) {\n        weavon_charge_work(L, (unsigned int)(work >> WEAVON_BYTE_STEP_SHIFT));\n        work = 0;\n      }\n      if (equal)\n        return init-1;\n",
            ),
            (
                "    const char *s2 = lmemfind(s + init, ls - init, p, lp);\n",
                "    const char *s2 = lmemfind(L, s + init, ls - init, p, lp);\n",
            ),
            (
                "    prepstate(&ms, L, s, ls, p, lp);\n    do {\n",
                "    prepstate(&ms, L, s, ls, p, lp);\n    do {\n      WEAVON_POLL(L);\n",
            ),
            (
                "  for (src = gm->src; src <= gm->ms.src_end; src++) {\n",
                "  for (src = gm->src; src <= gm->ms.src_end; src++) {\n    WEAVON_POLL(L);\n",
            ),
            (
                "  while ((p = (char *)memchr(news, L_ESC, l)) != NULL) {\n",
                "  while ((p = (char *)memchr(news, L_ESC, l)) != NULL) {\n    WEAVON_POLL(L);\n",
            ),
            (
                "  while (n < max_s) {\n",
                "  while (n < max_s) {\n    WEAVON_POLL(L);\n",
            ),
            (
                "      do {  /* look for a ']' */\n        if (l_unlikely(p == ms->p_end))\n",
                "      do {  /* look for a ']' */\n        WEAVON_POLL(ms->L);\n        if (l_unlikely(p == ms->p_end))\n",
            ),
            (
                "static int matchbracketclass (int c, const char *p, const char *ec) {\n",
                "static int matchbracketclass (MatchState *ms, int c, const char *p,\n                              const char *ec) {\n",
            ),
            (
                "  while (++p < ec) {\n",
                "  while (++p < ec) {\n    WEAVON_POLL(ms->L);\n",
            ),
            (
                "      case '[': return matchbracketclass(c, p, ep-1);\n",
                "      case '[': return matchbracketclass(ms, c, p, ep-1);\n",
            ),
            (
                "            if (!matchbracketclass(uchar(previous), p, ep - 1) &&\n               matchbracketclass(uchar(*s), p, ep - 1)) {\n",
                "            if (!matchbracketclass(ms, uchar(previous), p, ep - 1) &&\n               matchbracketclass(ms, uchar(*s), p, ep - 1)) {\n",
            ),
            (
                "static int nospecials (const char *p, size_t l) {\n  size_t upto = 0;\n  do {\n",
                "static int nospecials (lua_State *L, const char *p, size_t l) {\n  size_t upto = 0;\n  do {\n    WEAVON_POLL(L);\n",
            ),
            (
                "  if (find && (lua_toboolean(L, 4) || nospecials(p, lp))) {\n",
                "  if (find && (lua_toboolean(L, 4) || nospecials(L, p, lp))) {\n",
            ),
            (
                "  luaL_buffinit(L, &b);\n  while (*fmt != '\\0') {\n",
                "  luaL_buffinit(L, &b);\n  while (*fmt != '\\0') {\n    WEAVON_POLL(L);\n",
            ),
            (
                "        while (len++ < (size_t)size)  /* pad extra space */\n          luaL_addchar(&b, LUAL_PACKPADBYTE);\n",
                "        while (len++ < (size_t)size) {  /* pad extra space */\n          WEAVON_POLL(L);\n          luaL_addchar(&b, LUAL_PACKPADBYTE);\n        }\n",
            ),
            (
                "  size_t totalsize = 0;  /* accumulate total size of result */\n  initheader(L, &h);\n  while (*fmt != '\\0') {\n",
                "  size_t totalsize = 0;  /* accumulate total size of result */\n  initheader(L, &h);\n  while (*fmt != '\\0') {\n    WEAVON_POLL(L);\n",
            ),
            (
                "  initheader(L, &h);\n  while (*fmt != '\\0') {\n    int size, ntoalign;\n    KOption opt = getdetails(&h, pos, &fmt, &size, &ntoalign);\n",
                "  initheader(L, &h);\n  while (*fmt != '\\0') {\n    WEAVON_POLL(L);\n    int size, ntoalign;\n    KOption opt = getdetails(&h, pos, &fmt, &size, &ntoalign);\n",
            ),
        ],
    ),
    (
        "ltablib.c",
        &[
            (
                "#include \"lualib.h\"\n",
                "#include \"lualib.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "      for (i = e; i > pos; i--) {  /* move up elements */\n",
                "      for (i = e; i > pos; i--) {  /* move up elements */\n        WEAVON_POLL(L);\n",
            ),
            (
                "  for ( ; pos < size; pos++) {\n",
                "  for ( ; pos < size; pos++) {\n    WEAVON_POLL(L);\n",
            ),
            (
                "      for (i = 0; i < n; i++) {\n",
                "      for (i = 0; i < n; i++) {\n        WEAVON_POLL(L);\n",
            ),
            (
                "      for (i = n - 1; i >= 0; i--) {\n",
                "      for (i = n - 1; i >= 0; i--) {\n        WEAVON_POLL(L);\n",
            ),
            (
                "  for (; i < last; i++) {\n",
                "  for (; i < last; i++) {\n    WEAVON_POLL(L);\n",
            ),
            (
                "  for (;;) {\n    /* next loop: repeat ++i while a[i] < P */\n",
                "  for (;;) {\n    WEAVON_POLL(L);\n    /* next loop: repeat ++i while a[i] < P */\n",
            ),
            (
                "    while ((void)lua_geti(L, 1, ++i), sort_comp(L, -1, -2)) {\n",
                "    while ((void)lua_geti(L, 1, ++i), sort_comp(L, -1, -2)) {\n      WEAVON_POLL(L);\n",
            ),
            (
                "    while ((void)lua_geti(L, 1, --j), sort_comp(L, -3, -1)) {\n",
                "    while ((void)lua_geti(L, 1, --j), sort_comp(L, -3, -1)) {\n      WEAVON_POLL(L);\n",
            ),
            (
                "  while (lo < up) {  /* loop for tail recursion */\n",
                "  while (lo < up) {  /* loop for tail recursion */\n    WEAVON_POLL(L);\n",
            ),
            (
                "  for (i = n; i >= 1; i--)  /* assign elements */\n    lua_seti(L, 1, i);\n",
                "  for (i = n; i >= 1; i--) {  /* assign elements */\n    WEAVON_POLL(L);\n    lua_seti(L, 1, i);\n  }\n",
            ),
            (
                "  for (; i < e; i++) {  /* push arg[i..e - 1] (to avoid overflows) */\n",
                "  for (; i < e; i++) {  /* push arg[i..e - 1] (to avoid overflows) */\n    WEAVON_POLL(L);\n",
            ),
        ],
    ),
    (
        "lutf8lib.c",
        &[
            (
                "#include \"lualib.h\"\n",
                "#include \"lualib.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "  while (posi <= posj) {\n    const char *s1 = utf8_decode(s + posi, NULL, !lax);\n",
                "  while (posi <= posj) {\n    WEAVON_POLL(L);\n    const char *s1 = utf8_decode(s + posi, NULL, !lax);\n",
            ),
            (
                "  for (s += posi - 1; s < se;) {\n    utfint code;\n",
                "  for (s += posi - 1; s < se;) {\n    WEAVON_POLL(L);\n    utfint code;\n",
            ),
            (
                "    for (i = 1; i <= n; i++) {\n      pushutfchar(L, i);\n",
                "    for (i = 1; i <= n; i++) {\n      WEAVON_POLL(L);\n      pushutfchar(L, i);\n",
            ),
            (
                "    while (posi > 0 && iscontp(s + posi)) posi--;\n",
                "    while (posi > 0 && iscontp(s + posi)) { WEAVON_POLL(L); posi--; }\n",
            ),
            (
                "       while (n < 0 && posi > 0) {  /* move back */\n",
                "       while (n < 0 && posi > 0) {  /* move back */\n         WEAVON_POLL(L);\n",
            ),
            (
                "       while (n > 0 && posi < (lua_Integer)len) {\n",
                "       while (n > 0 && posi < (lua_Integer)len) {\n         WEAVON_POLL(L);\n",
            ),
            (
                "         do {  /* find beginning of previous character */\n",
                "         do {  /* find beginning of previous character */\n           WEAVON_POLL(L);\n",
            ),
            (
                "         do {  /* find beginning of next character */\n",
                "         do {  /* find beginning of next character */\n           WEAVON_POLL(L);\n",
            ),
            (
                "    while (iscontp(s + n)) n++;  /* go to next character */\n",
                "    while (iscontp(s + n)) { WEAVON_POLL(L); n++; }  /* go to next character */\n",
            ),
        ],
    ),
    (
        "ldebug.c",
        &[
            (
                "#include \"lvm.h\"\n",
                "#include \"lvm.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "  if (L->errfunc != 0) {  /* is there an error handling function? */\n",
                "  if (L->errfunc != 0 && !weavon_is_stopped(L)) {  /* is there an error handling function? */\n",
            ),
            (
                "  pc++;  /* reference is always next instruction */\n  ci->u.l.savedpc = pc;  /* save 'pc' */\n",
                "  pc++;  /* reference is always next instruction */\n  ci->u.l.savedpc = pc;  /* save 'pc' */\n  if (l_unlikely(weavon_any_due()))\n    weavon_pay_debt(L, ci);\n",
            ),
            (
                "  if (counthook)\n    luaD_hook(L, LUA_HOOKCOUNT, -1, 0, 0);  /* call count hook */\n",
                "  if (counthook) {\n    if (!L->allowhook)  /* 'luaD_hook' would skip the hook of the host */\n      weavon_charge_work(L, (unsigned int)G(L)->weavon_host_steps);\n    luaD_hook(L, LUA_HOOKCOUNT, -1, 0, 0);  /* call count hook */\n  }\n",
            ),
        ],
    ),
    (
        "lfunc.c",
        &[
            (
                "#include \"lstate.h\"\n",
                "#include \"lstate.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "    prepcallclosemth(L, tbc, status, yy);  /* close variable */\n    level = restorestack(L, levelrel);\n",
                "    if (!weavon_is_stopped(L)) {\n      prepcallclosemth(L, tbc, status, yy);  /* close variable */\n      level = restorestack(L, levelrel);\n    }\n",
            ),
        ],
    ),
    (
        "lgc.c",
        &[
            (
                "#include \"ltm.h\"\n",
                "#include \"ltm.h\"\n#include \"weavon_poll.h\"\n\nstatic int weavon_refuses_finalizer (lua_State *L, GCObject *o, Table *mt);\nstatic void weavon_mark_matches (global_State *g);\n",
            ),
            (
                "  markobject(g, L);  /* mark running thread */\n",
                "  markobject(g, L);  /* mark running thread */\n  weavon_mark_matches(g);\n",
            ),
            (
                "  if (tofinalize(o) ||                 /* obj. is already marked... */\n",
                "  if (tofinalize(o) ||                 /* obj. is already marked... */\n      weavon_refuses_finalizer(L, o, mt) ||\n",
            ),
            (
                "      luaE_warnerror(L, \"__gc\");\n      L->top.p--;  /* pops error object */\n",
                "      luaE_warnerror(L, \"__gc\");\n      L->top.p--;  /* pops error object */\n      if (weavon_is_stopped(L))\n        L->hookcount = 1;  /* the next instruction gives the stop again */\n",
            ),
            (
                "    else  /* all weak */\n      linkgclist(h, g->allweak);  /* nothing to traverse now */\n",
                "    else {  /* all weak */\n      if (g->gcstate == GCSpropagate)\n        linkgclist(h, g->grayagain);  /* must visit again its metatable */\n      else\n        linkgclist(h, g->allweak);  /* must clear collected entries */\n    }\n",
            ),
        ],
    ),
    (
        "lbaselib.c",
        &[
            (
                "#include \"lualib.h\"\n",
                "#include \"lualib.h\"\n#include \"weavon_poll.h\"\n\nint weavon_finalizer_message (lua_State *L, int mt);\n",
            ),
            (
                "    return luaL_error(L, \"cannot change a protected metatable\");\n  lua_settop(L, 2);\n",
                "    return luaL_error(L, \"cannot change a protected metatable\");\n  if (t == LUA_TTABLE && weavon_finalizer_message(L, 2))\n    return lua_error(L);\n  lua_settop(L, 2);\n",
            ),
            (
                "  if (l_unlikely(status != LUA_OK && status != LUA_YIELD)) {  /* error? */\n    lua_pushboolean(L, 0);  /* first result (false) */\n",
                "  if (l_unlikely(status != LUA_OK && status != LUA_YIELD)) {  /* error? */\n    if (weavon_is_stopped(L)) {\n      weavon_throw_stopped(L);\n    }\n    lua_pushboolean(L, 0);  /* first result (false) */\n",
            ),
            (
                "  for (i = 1; i <= n; i++) {  /* for each argument */\n",
                "  for (i = 1; i <= n; i++) {  /* for each argument */\n    WEAVON_POLL(L);\n",
            ),
            (
                "  for (i = 2; i <= n; i++)\n    luaL_checkstring(L, i);  /* make sure all arguments are strings */\n",
                "  for (i = 2; i <= n; i++) {\n    WEAVON_POLL(L);\n    luaL_checkstring(L, i);  /* make sure all arguments are strings */\n  }\n",
            ),
            (
                "  for (i = 1; i < n; i++)  /* compose warning */\n    lua_warning(L, lua_tostring(L, i), 1);\n",
                "  for (i = 1; i < n; i++) {  /* compose warning */\n    WEAVON_POLL(L);\n    lua_warning(L, lua_tostring(L, i), 1);\n  }\n",
            ),
            (
                "static const char *b_str2int (const char *s, int base, lua_Integer *pn) {\n",
                "static const char *b_str2int (lua_State *L, const char *s, int base,\n                               lua_Integer *pn) {\n",
            ),
            (
                "  do {\n    int digit = (isdigit((unsigned char)*s)) ? *s - '0'\n",
                "  do {\n    WEAVON_POLL(L);\n    int digit = (isdigit((unsigned char)*s)) ? *s - '0'\n",
            ),
            (
                "    if (b_str2int(s, (int)base, &n) == s + l) {\n",
                "    if (l >= 4096u)\n      weavon_charge_work(L, (unsigned int)((l >> WEAVON_SPACE_STEP_SHIFT) < 100000000u\n                                           ? (l >> WEAVON_SPACE_STEP_SHIFT) : 100000000u));\n    if (b_str2int(L, s, (int)base, &n) == s + l) {\n",
            ),
            (
                "  else {  /* error (message is on top of the stack) */\n    luaL_pushfail(L);\n",
                "  else {  /* error (message is on top of the stack) */\n    if (weavon_is_stopped(L))\n      return lua_error(L);\n    luaL_pushfail(L);\n",
            ),
        ],
    ),
    (
        "lcorolib.c",
        &[
            (
                "#include \"lualib.h\"\n",
                "#include \"lualib.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "  if (l_unlikely(r < 0)) {\n    lua_pushboolean(L, 0);\n",
                "  if (l_unlikely(r < 0)) {\n    if (weavon_is_stopped(L)) {\n      weavon_throw_stopped(L);\n    }\n    lua_pushboolean(L, 0);\n",
            ),
            (
                "  if (l_unlikely(r < 0)) {  /* error? */\n    int stat = lua_status(co);\n",
                "  if (l_unlikely(r < 0)) {  /* error? */\n    if (weavon_is_stopped(L)) {\n      weavon_throw_stopped(L);\n    }\n    int stat = lua_status(co);\n",
            ),
            (
                "      else {\n        lua_pushboolean(L, 0);\n        lua_xmove(co, L, 1);  /* move error message */\n",
                "      else {\n        if (weavon_is_stopped(L)) {\n          weavon_throw_stopped(L);\n        }\n        lua_pushboolean(L, 0);\n        lua_xmove(co, L, 1);  /* move error message */\n",
            ),
        ],
    ),
    (
        "ldo.c",
        &[
            (
                "#include \"ltable.h\"\n",
                "#include \"ltable.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "    if (l_likely(newsize <= LUAI_MAXSTACK))\n      return luaD_reallocstack(L, newsize, raiseerror);\n  }\n  /* else stack overflow */\n  /* add extra size to be able to handle the error message */\n  luaD_reallocstack(L, ERRORSTACKSIZE, raiseerror);\n  if (raiseerror)\n    luaG_runerror(L, \"stack overflow\");\n",
                "    if (l_likely(newsize <= LUAI_MAXSTACK)) {\n      int ok = luaD_reallocstack(L, newsize, raiseerror);\n      if (ok && raiseerror && newsize >= 1024) {\n        weavon_charge_work(L, (unsigned int)newsize * 64u);\n      }\n      return ok;\n    }\n  }\n  /* else stack overflow */\n  /* add extra size to be able to handle the error message */\n  luaD_reallocstack(L, ERRORSTACKSIZE, raiseerror);\n  if (raiseerror) {\n    weavon_charge_work(L, (unsigned int)LUAI_MAXSTACK * 64u);\n    luaG_runerror(L, \"stack overflow\");\n  }\n",
            ),
            (
                "  L->nCcalls += inc;\n  if (l_unlikely(getCcalls(L) >= LUAI_MAXCCALLS)) {\n",
                "  L->nCcalls += inc;\n  if (l_unlikely(getCcalls(L) >= LUAI_MAXCCALLS || weavon_cstack_short())) {\n",
            ),
            (
                "  if (getCcalls(L) >= LUAI_MAXCCALLS)\n    return resume_error(L, \"C stack overflow\", nargs);\n",
                "  if (getCcalls(L) >= LUAI_MAXCCALLS || weavon_cstack_short())\n    return resume_error(L, \"C stack overflow\", nargs);\n",
            ),
            (
                "  /* generic case */\n  firstresult = L->top.p - nres;  /* index of first result */\n",
                "  /* generic case */\n  weavon_owe(L, cast_sizet(wanted) >> WEAVON_VALUE_STEP_SHIFT);\n  firstresult = L->top.p - nres;  /* index of first result */\n",
            ),
            (
                "      for (i = 0; i < narg1; i++)  /* move down function and arguments */\n",
                "      weavon_owe(L, cast_sizet(narg1) >> WEAVON_VALUE_STEP_SHIFT);\n      for (i = 0; i < narg1; i++)  /* move down function and arguments */\n",
            ),
        ],
    ),
    (
        "liolib.c",
        &[(
            "  luaL_setmetatable(L, LUA_FILEHANDLE);\n  return p;\n",
            "  luaL_setmetatable(L, LUA_FILEHANDLE);\n  weavon_track_file(L);\n  return p;\n",
        )],
    ),
    (
        "loslib.c",
        &[
            (
                "#include \"lualib.h\"\n",
                "#include \"lualib.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "  int op = luaL_checkoption(L, 2, \"all\", catnames);\n",
                "  int op = luaL_checkoption(L, 2, \"all\", catnames);\n  if (l != NULL)\n    weavon_taint(L);\n",
            ),
            (
                "    while (s < se) {\n",
                "    while (s < se) {\n      WEAVON_POLL(L);\n",
            ),
        ],
    ),
    (
        "lstate.c",
        &[
            (
                "#include \"ltm.h\"\n",
                "#include \"ltm.h\"\n#include \"weavon_poll.h\"\n",
            ),
            (
                "void luaE_checkcstack (lua_State *L) {\n  if (getCcalls(L) == LUAI_MAXCCALLS)\n    luaG_runerror(L, \"C stack overflow\");\n  else if (getCcalls(L) >= (LUAI_MAXCCALLS / 10 * 11))\n    luaD_errerr(L);  /* error while handling stack error */\n}\n",
                WEAVON_CSTACK_C,
            ),
            (
                "  L->nCcalls++;\n  if (l_unlikely(getCcalls(L) >= LUAI_MAXCCALLS))\n    luaE_checkcstack(L);\n",
                "  L->nCcalls++;\n  if (l_unlikely(getCcalls(L) >= LUAI_MAXCCALLS || weavon_cstack_short()))\n    luaE_checkcstack(L);\n",
            ),
            (
                "static void close_state (lua_State *L) {\n  global_State *g = G(L);\n",
                "static void close_state (lua_State *L) {\n  global_State *g = G(L);\n  weavon_forget_debt(g);\n",
            ),
            (
                "  luaM_freearray(L, G(L)->strt.hash, G(L)->strt.size);\n",
                "  weavon_ctrl_drop_rs(g->weavon_ctrl);\n  luaM_freearray(L, G(L)->strt.hash, G(L)->strt.size);\n",
            ),
            (
                "  g->ud_warn = NULL;\n",
                "  g->ud_warn = NULL;\n  g->weavon_ctrl = NULL;\n  g->weavon_host_steps = 0;\n  g->weavon_match = NULL;\n",
            ),
        ],
    ),
    (
        "lstring.c",
        &[
            (
                "  return (a == b) ||  /* same instance or... */\n    ((len == b->u.lnglen) &&  /* equal length and ... */\n     (memcmp(getlngstr(a), getlngstr(b), len) == 0));  /* equal contents */\n",
                "  if (a == b)\n    return 1;\n  if (len != b->u.lnglen)\n    return 0;\n  weavon_add_debt(len >> WEAVON_BYTE_STEP_SHIFT);\n  return (memcmp(getlngstr(a), getlngstr(b), len) == 0);  /* equal contents */\n",
            ),
            (
                "    size_t len = ts->u.lnglen;\n    ts->hash = luaS_hash(getlngstr(ts), len, ts->hash);\n",
                "    size_t len = ts->u.lnglen;\n    weavon_add_debt(len);\n    ts->hash = luaS_hash(getlngstr(ts), len, ts->hash);\n",
            ),
            (
                "  TString *ts = createstrobj(L, l, LUA_VLNGSTR, G(L)->seed);\n",
                "  TString *ts = createstrobj(L, l, LUA_VLNGSTR, G(L)->seed);\n  weavon_owe(L, l >> WEAVON_BYTE_STEP_SHIFT);\n",
            ),
        ],
    ),
    (
        "lvm.c",
        &[
            (
                "  size_t rl2 = tsslen(ts2);\n",
                "  size_t rl2 = tsslen(ts2);\n  weavon_add_debt(((rl1 < rl2) ? rl1 : rl2) >> WEAVON_ORDER_STEP_SHIFT);\n",
            ),
            (
                "        last += n;\n",
                "        weavon_owe(L, cast_sizet(n) >> WEAVON_VALUE_STEP_SHIFT);\n        last += n;\n",
            ),
        ],
    ),
    (
        "lobject.c",
        &[(
            "size_t luaO_str2num (const char *s, TValue *o) {\n  lua_Integer i; lua_Number n;\n  const char *e;\n",
            "size_t luaO_str2num (const char *s, TValue *o) {\n  lua_Integer i; lua_Number n;\n  const char *e;\n  weavon_add_debt(strlen(s));\n",
        )],
    ),
    (
        "ltm.c",
        &[(
            "  for (i = 0; i < wanted && i < nextra; i++)\n    setobjs2s(L, where + i, ci->func.p - nextra + i);\n",
            "  weavon_owe(L, cast_sizet(wanted) >> WEAVON_VALUE_STEP_SHIFT);\n  for (i = 0; i < wanted && i < nextra; i++)\n    setobjs2s(L, where + i, ci->func.p - nextra + i);\n",
        )],
    ),
    (
        "lapi.c",
        &[(
            "  from->top.p -= n;\n  for (i = 0; i < n; i++) {\n",
            "  from->top.p -= n;\n  weavon_owe(to, cast_sizet(n) >> WEAVON_VALUE_STEP_SHIFT);\n  for (i = 0; i < n; i++) {\n",
        )],
    ),
    (
        "lzio.c",
        &[(
            "  if (buff == NULL || size == 0)\n    return EOZ;\n",
            "  if (buff == NULL || size == 0)\n    return EOZ;\n  weavon_owe(L, size);\n",
        )],
    ),
    (
        "llex.c",
        &[(
            "void luaX_next (LexState *ls) {\n  ls->lastline = ls->linenumber;\n",
            "void luaX_next (LexState *ls) {\n  weavon_owe(ls->L, WEAVON_TOKEN_STEPS);\n  if (l_unlikely(weavon_work_debt >= WEAVON_DEBT_STEP))\n    weavon_charge_work(ls->L, 0);\n  ls->lastline = ls->linenumber;\n",
        )],
    ),
];

/// The vendored files in `lua-5.4.8/` and `lpeg-1.1.0/` stay byte-identical to
/// upstream so `sources.rs` SHA-256 verification remains intact.
pub(super) fn generate(lua_dir: &Path, out: &Path) -> std::io::Result<()> {
    let poll_h = concat!(
        "#ifndef WEAVON_POLL_H\n",
        "#define WEAVON_POLL_H\n",
        "#include \"lua.h\"\n",
        "#include <stddef.h>\n",
        "extern void weavon_poll_interrupt(lua_State *L);\n",
        "extern void weavon_charge_work(lua_State *L, unsigned int steps);\n",
        "extern int weavon_is_stopped(lua_State *L);\n",
        "extern int weavon_called_by_gc(lua_State *L);\n",
        "extern void *weavon_tagged(lua_State *L, int idx, const void *key);\n",
        "extern void weavon_taint(lua_State *L);\n",
        "extern void weavon_track_file(lua_State *L);\n",
        "extern void weavon_throw_stopped(lua_State *L);\n",
        "extern size_t weavon_stack_left(const void *at);\n",
        "extern int weavon_cstack_short(void);\n",
        "extern void *weavon_get_ctrl(lua_State *L);\n",
        "extern void weavon_ctrl_drop_rs(void *ctrl);\n",
        "extern int weavon_check_alloc_rs(void *ctrl, size_t lua_used, size_t extra_bytes);\n",
        "#if defined(_MSC_VER)\n",
        "#define WEAVON_TLS __declspec(thread)\n",
        "#elif defined(__GNUC__) || defined(__clang__)\n",
        "#define WEAVON_TLS __thread\n",
        "#else\n",
        "#define WEAVON_TLS _Thread_local\n",
        "#endif\n",
        "extern WEAVON_TLS unsigned int weavon_poll_counter;\n",
        "extern WEAVON_TLS unsigned long long weavon_work_debt;\n",
        "extern unsigned long long weavon_take_debt(lua_State *L);\n",
        "#define WEAVON_DEBT_STEP 1024u\n",
        "#define WEAVON_POLL_STEPS 1024u\n",
        "#define WEAVON_POLL_MASK (WEAVON_POLL_STEPS - 1u)\n",
        "#define WEAVON_BYTE_STEP_SHIFT 6\n",
        "#define WEAVON_ORDER_STEP_SHIFT 5\n",
        "#define WEAVON_VALUE_STEP_SHIFT 2\n",
        "#define WEAVON_SPACE_STEP_SHIFT 3\n",
        "#define WEAVON_POLL(L) \\\n",
        "  do { \\\n",
        "    if (((++weavon_poll_counter) & WEAVON_POLL_MASK) == 0u) { \\\n",
        "      weavon_poll_interrupt((L)); \\\n",
        "    } \\\n",
        "  } while (0)\n",
        "#define WEAVON_POLL_LIGHT(L) \\\n",
        "  do { \\\n",
        "    if (((++weavon_poll_counter) & WEAVON_POLL_MASK) == 0u) { \\\n",
        "      weavon_charge_work((L), 16u); \\\n",
        "    } \\\n",
        "  } while (0)\n",
        "#endif\n",
    );
    std::fs::write(out.join("weavon_poll.h"), poll_h)?;

    for (name, patches) in INSTRUMENTED_FILES {
        instrument(lua_dir, out, name, patches)?;
    }

    let guards = read_utf8_lf(Path::new("src/debug_guard.c"))?;
    let table = format!("{guards}\n\nstatic const luaL_Reg dblib[] = {{\n");
    let mut patches = Vec::new();
    for name in [
        "debug",
        "getuservalue",
        "gethook",
        "getinfo",
        "getlocal",
        "getregistry",
        "getmetatable",
        "getupvalue",
        "upvaluejoin",
        "upvalueid",
        "setuservalue",
        "sethook",
        "setlocal",
        "setmetatable",
        "setupvalue",
        "setcstacklimit",
    ] {
        patches.push((
            format!("  {{\"{name}\", db_{name}}},\n"),
            format!("  {{\"{name}\", weavon_db_{name}}},\n"),
        ));
    }
    patches.push(("static const luaL_Reg dblib[] = {\n".to_owned(), table));
    let patches: Vec<(&str, &str)> = patches
        .iter()
        .map(|(needle, replacement)| (needle.as_str(), replacement.as_str()))
        .collect();
    instrument(lua_dir, out, "ldblib.c", &patches)?;

    let lstate_h = read_utf8_lf(&lua_dir.join("lstate.h"))?;
    let lstate_h = patch_once(&lstate_h, "lstate.h", GLOBAL_STATE.0, GLOBAL_STATE.1)?;
    std::fs::write(out.join("lstate.h"), lstate_h)?;

    for file in ["weavon_debt.c", "weavon_finalizer.c", "weavon_state.c"] {
        std::fs::write(out.join(file), read_utf8_lf(&Path::new("src").join(file))?)?;
    }

    Ok(())
}
