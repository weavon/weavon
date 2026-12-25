use std::path::Path;

use super::{patch_once, read_utf8_lf};

const LPEG_FILES: [&str; 13] = [
    "lpcap.c",
    "lpcap.h",
    "lpcode.c",
    "lpcode.h",
    "lpcset.c",
    "lpcset.h",
    "lpprint.c",
    "lpprint.h",
    "lptree.c",
    "lptree.h",
    "lptypes.h",
    "lpvm.c",
    "lpvm.h",
];

pub(super) fn generate(lpeg_dir: &Path, out: &Path) -> std::io::Result<()> {
    let folder = out.join("lpeg");
    std::fs::create_dir_all(&folder)?;
    for name in LPEG_FILES {
        let mut text = read_utf8_lf(&lpeg_dir.join(name))?;
        for (needle, replacement) in patches(name) {
            text = patch_once(&text, name, needle, replacement)?;
        }
        std::fs::write(folder.join(name), text)?;
    }
    std::fs::write(folder.join("weavon_lpeg.h"), include_str!("weavon_lpeg.h"))?;
    Ok(())
}

type Patches = &'static [(&'static str, &'static str)];

fn patches(name: &str) -> Patches {
    match name {
        "lptree.h" => LPTREE_H,
        "lpcode.h" => LPCODE_H,
        "lpcode.c" => LPCODE_C,
        "lptree.c" => LPTREE_C,
        "lpvm.c" => LPVM_C,
        "lpcap.c" => LPCAP_C,
        "lpcap.h" => LPCAP_H,
        "lpvm.h" => LPVM_H,
        _ => &[],
    }
}

const LPTREE_H: Patches = &[(
    "typedef struct Pattern {\n  union Instruction *code;\n  TTree tree[1];\n} Pattern;\n",
    "typedef struct Pattern {\n  TTree tree[1];\n} Pattern;\n",
)];

const LPCODE_H: Patches = &[(
    "int lp_gc (lua_State *L);\nInstruction *compile (lua_State *L, Pattern *p, uint size);\nvoid freecode (lua_State *L, Pattern *p);\n",
    "Instruction *compile (lua_State *L, Pattern *p, int idx, uint size);\nInstruction *lp_tocode (lua_State *L, int idx);\n",
)];

const LPCODE_C: Patches = &[
    (
        "#include <limits.h>\n",
        "#include <limits.h>\n#include <stddef.h>\n#include <string.h>\n",
    ),
    (
        "typedef struct CompileState {\n  Pattern *p;  /* pattern being compiled */\n  int ncode;  /* next position in p->code to be filled */\n",
        "typedef struct CompileState {\n  Instruction *code;  /* code being compiled, after its 'codesize' slot */\n  int slot;\n  int ncode;  /* next position in 'code' to be filled */\n",
    ),
    (
        r#"static void finishrelcode (lua_State *L, Pattern *p, Instruction *block,
                                         int size) {
  if (block == NULL)
    luaL_error(L, "not enough memory");
  block->codesize = size;
  p->code = (Instruction *)block + 1;
}


/*
** Initialize array 'p->code'
*/
static void newcode (lua_State *L, Pattern *p, int size) {
  void *ud;
  Instruction *block;
  lua_Alloc f = lua_getallocf(L, &ud);
  size++;  /* slot for 'codesize' */
  block = (Instruction*) f(ud, NULL, 0, size * sizeof(Instruction));
  finishrelcode(L, p, block, size);
}


void freecode (lua_State *L, Pattern *p) {
  if (p->code != NULL) {
    void *ud;
    lua_Alloc f = lua_getallocf(L, &ud);
    uint osize = p->code[-1].codesize;
    f(ud, p->code - 1, osize * sizeof(Instruction), 0);  /* free block */
  }
}


/*
** Assume that 'nsize' is not zero and that 'p->code' already exists.
*/
static void realloccode (lua_State *L, Pattern *p, int nsize) {
  void *ud;
  lua_Alloc f = lua_getallocf(L, &ud);
  Instruction *block = p->code - 1;
  uint osize = block->codesize;
  nsize++;  /* add the 'codesize' slot to size */
  block = (Instruction*) f(ud, block, osize * sizeof(Instruction),
                                      nsize * sizeof(Instruction));
  finishrelcode(L, p, block, nsize);
}
"#,
        r#"static const char codekey = 0;


typedef struct CodeBlock {
  const void *key;  /* 'codekey', the tag of 'weavon_tagged' */
  Instruction code[1];  /* the 'codesize' slot, then the instructions */
} CodeBlock;


Instruction *lp_tocode (lua_State *L, int idx) {
  CodeBlock *block = (CodeBlock *)weavon_tagged(L, idx, &codekey);
  return (block != NULL) ? block->code + 1 : NULL;
}


static void realloccode (CompileState *compst, int nsize) {
  lua_State *L = compst->L;
  CodeBlock *block = (CodeBlock *)lua_newuserdatauv(L,
    offsetof(CodeBlock, code) + ((size_t)nsize + 1) * sizeof(Instruction), 0);
  block->key = &codekey;
  block->code[0].codesize = nsize + 1;  /* add the 'codesize' slot to size */
  if (compst->code != NULL) {
    int ncopy = compst->code[-1].codesize - 1;
    if (ncopy > nsize)
      ncopy = nsize;
    memcpy(block->code + 1, compst->code, (size_t)ncopy * sizeof(Instruction));
  }
  lua_replace(L, compst->slot);
  compst->code = block->code + 1;
}
"#,
    ),
    (
        "  int size = compst->p->code[-1].codesize - 1;\n",
        "  int size = compst->code[-1].codesize - 1;\n",
    ),
    (
        "    realloccode(compst->L, compst->p, nsize);\n",
        "    realloccode(compst, nsize);\n",
    ),
    (
        "#define getinstr(cs,i)\t\t((cs)->p->code[i])\n",
        "#define getinstr(cs,i)\t\t((cs)->code[i])\n",
    ),
    (
        "  int i;\n  Instruction *code = compst->p->code;\n",
        "  int i;\n  Instruction *code = compst->code;\n",
    ),
    (
        "static void peephole (CompileState *compst) {\n  Instruction *code = compst->p->code;\n",
        "static void peephole (CompileState *compst) {\n  Instruction *code = compst->code;\n",
    ),
    (
        r#"Instruction *compile (lua_State *L, Pattern *p, uint size) {
  CompileState compst;
  compst.p = p;  compst.ncode = 0;  compst.L = L;
  newcode(L, p, size/2u + 2);  /* set initial size */
  codegen(&compst, p->tree, 0, NOINST, fullset);
  addinstruction(&compst, IEnd, 0);
  realloccode(L, p, compst.ncode);  /* set final size */
  peephole(&compst);
  return p->code;
}
"#,
        r#"Instruction *compile (lua_State *L, Pattern *p, int idx, uint size) {
  CompileState compst;
  luaL_checkstack(L, 4, "not enough stack");
  lua_pushnil(L);
  compst.code = NULL;  compst.slot = lua_gettop(L);
  compst.ncode = 0;  compst.L = L;
  realloccode(&compst, size/2u + 2);  /* set initial size */
  codegen(&compst, p->tree, 0, NOINST, fullset);
  addinstruction(&compst, IEnd, 0);
  realloccode(&compst, compst.ncode);  /* set final size */
  peephole(&compst);
  lua_setiuservalue(L, idx, WEAVON_LPEG_CODE_UV);
  return compst.code;
}
"#,
    ),
    (
        "    uint nsize = size + (size >> 1) + n;\n",
        "    lua_Integer nsize = (lua_Integer)size + (size >> 1) + n;\n",
    ),
    (
        "int fixedlen (TTree *tree) {\n",
        r#"static int saturating_addlen (int len1, int len2) {
  return (len1 > INT_MAX - len2) ? INT_MAX : len1 + len2;
}


int fixedlen (TTree *tree) {
"#,
    ),
    (
        "    case TChar: case TSet: case TAny:\n      return len + 1;\n",
        "    case TChar: case TSet: case TAny:\n      return saturating_addlen(len, 1);\n",
    ),
    (
        "      return (tree->cap == sib1(tree)->cap) ? len + tree->cap : -1;\n",
        "      return (tree->cap == sib1(tree)->cap) ? saturating_addlen(len, tree->cap) : -1;\n",
    ),
    (
        "      if (n1 < 0)\n        return -1;\n      else\n        return len + n1;\n",
        "      if (n1 < 0)\n        return -1;\n      else\n        return saturating_addlen(len, n1);\n",
    ),
    (
        "      len += n1; tree = sib2(tree); goto tailcall;\n",
        "      len = saturating_addlen(len, n1); tree = sib2(tree); goto tailcall;\n",
    ),
    (
        "      if (n1 != n2 || n1 < 0)\n        return -1;\n      else\n        return len + n1;\n",
        "      if (n1 != n2 || n1 < 0)\n        return -1;\n      else\n        return saturating_addlen(len, n1);\n",
    ),
    (
        "#include \"lpcode.h\"\n#include \"lpcset.h\"\n",
        "#include \"lpcode.h\"\n#include \"lpcset.h\"\n#include \"weavon_lpeg.h\"\n",
    ),
    (
        "int hascaptures (TTree *tree) {\n",
        r#"static int hascaptures_walk (TTree *tree);

int hascaptures (TTree *tree) {
  int result;
  if (!weavon_lpeg_descend())
    return 0;
  result = hascaptures_walk(tree);
  weavon_lpeg_leave(1);
  return result;
}

static int hascaptures_walk (TTree *tree) {
"#,
    ),
    (
        "int checkaux (TTree *tree, int pred) {\n",
        r#"static int checkaux_walk (TTree *tree, int pred);

int checkaux (TTree *tree, int pred) {
  int result;
  if (!weavon_lpeg_descend())
    return 0;
  result = checkaux_walk(tree, pred);
  weavon_lpeg_leave(1);
  return result;
}

static int checkaux_walk (TTree *tree, int pred) {
"#,
    ),
    (
        "int fixedlen (TTree *tree) {\n",
        r#"static int fixedlen_walk (TTree *tree);

int fixedlen (TTree *tree) {
  int len;
  if (!weavon_lpeg_descend())
    return 0;
  len = fixedlen_walk(tree);
  weavon_lpeg_leave(1);
  return len;
}

static int fixedlen_walk (TTree *tree) {
"#,
    ),
    (
        "static int getfirst (TTree *tree, const Charset *follow, Charset *firstset) {\n",
        r#"static int getfirst_walk (TTree *tree, const Charset *follow,
                                        Charset *firstset);

static int getfirst (TTree *tree, const Charset *follow, Charset *firstset) {
  int result;
  if (!weavon_lpeg_descend()) {
    *firstset = *fullset;
    return 1;
  }
  result = getfirst_walk(tree, follow, firstset);
  weavon_lpeg_leave(1);
  return result;
}

static int getfirst_walk (TTree *tree, const Charset *follow,
                                        Charset *firstset) {
"#,
    ),
    (
        "static int headfail (TTree *tree) {\n",
        r#"static int headfail_walk (TTree *tree);

static int headfail (TTree *tree) {
  int result;
  if (!weavon_lpeg_descend())
    return 0;
  result = headfail_walk(tree);
  weavon_lpeg_leave(1);
  return result;
}

static int headfail_walk (TTree *tree) {
"#,
    ),
    (
        "static void codegen (CompileState *compst, TTree *tree, int opt, int tt,\n                     const Charset *fl) {\n",
        r#"static void codegen_walk (CompileState *compst, TTree *tree, int opt,
                          int tt, const Charset *fl);

static void codegen (CompileState *compst, TTree *tree, int opt, int tt,
                     const Charset *fl) {
  weavon_lpeg_descend_or_raise(compst->L, 1);
  codegen_walk(compst, tree, opt, tt, fl);
  weavon_lpeg_leave(1);
}

static void codegen_walk (CompileState *compst, TTree *tree, int opt,
                          int tt, const Charset *fl) {
"#,
    ),
    (
        "static void codegrammar (CompileState *compst, TTree *grammar) {\n",
        r#"static void codegrammar_walk (CompileState *compst, TTree *grammar);

static void codegrammar (CompileState *compst, TTree *grammar) {
  weavon_lpeg_descend_or_raise(compst->L, WEAVON_LPEG_GRAMMARCOST);
  codegrammar_walk(compst, grammar);
  weavon_lpeg_leave(WEAVON_LPEG_GRAMMARCOST);
}

static void codegrammar_walk (CompileState *compst, TTree *grammar) {
"#,
    ),
    (
        "  codegen(&compst, p->tree, 0, NOINST, fullset);\n",
        "  codegen(&compst, p->tree, 0, NOINST, fullset);\n  weavon_lpeg_raise_stop(L);\n",
    ),
    (
        "      for (c = tree->key; c <= sib1(tree)->key; c++)\n        setchar(firstset->cs, c);\n",
        "      /* For a negative code point, 'codeutftree' can store a first byte\n      ** above UCHAR_MAX */\n      for (c = tree->key; c <= sib1(tree)->key && c <= UCHAR_MAX; c++)\n        setchar(firstset->cs, c);\n",
    ),
];

const LPTREE_C: Patches = &[
    (
        r#"/*
** create a pattern followed by a tree with 'len' nodes. Set its
** uservalue (the 'ktable') equal to its metatable. (It could be any
** empty sequence; the metatable is at hand here, so we use it.)
*/
static TTree *newtree (lua_State *L, int len) {
  size_t size = offsetof(Pattern, tree) + len * sizeof(TTree);
  Pattern *p = (Pattern *)lua_newuserdata(L, size);
  luaL_getmetatable(L, PATTERN_T);
  lua_pushvalue(L, -1);
  lua_setuservalue(L, -3);
  lua_setmetatable(L, -2);
  p->code = NULL;
  return p->tree;
}
"#,
        r#"static const char emptyktable = 0;

#define MAXTREESIZE	((lua_Integer)(INT_MAX / (int)sizeof(TTree)))


static TTree *newtree (lua_State *L, lua_Integer len) {
  Pattern *p;
  if (len < 1 || len > MAXTREESIZE)
    luaL_error(L, "pattern too large");
  weavon_charge_nodes(L, len);
  p = (Pattern *)lua_newuserdatauv(L,
        offsetof(Pattern, tree) + (size_t)len * sizeof(TTree), WEAVON_LPEG_CODE_UV);
  luaL_setmetatable(L, PATTERN_T);
  if (lua_rawgetp(L, LUA_REGISTRYINDEX, &emptyktable) != LUA_TTABLE) {
    lua_pop(L, 1);
    lua_newtable(L);
    lua_pushvalue(L, -1);
    lua_rawsetp(L, LUA_REGISTRYINDEX, &emptyktable);
  }
  lua_setiuservalue(L, -2, WEAVON_LPEG_KTABLE_UV);
  return p->tree;
}
"#,
    ),
    (
        "  return compile(L, p, getsize(L, idx));\n}\n",
        r#"  return compile(L, p, idx, getsize(L, idx));
}


/*
** Lua keeps the memory of a full userdata only while the userdata is
** alive. So the caller keeps the pushed code block on the stack while it
** uses the instructions.
*/
static Instruction *getcode (lua_State *L, Pattern *p, int idx) {
  Instruction *code;
  if (lua_getiuservalue(L, idx, WEAVON_LPEG_CODE_UV) == LUA_TNIL) {
    lua_pop(L, 1);
    prepcompile(L, p, idx);
    lua_getiuservalue(L, idx, WEAVON_LPEG_CODE_UV);
  }
  code = lp_tocode(L, -1);
  if (code == NULL)
    luaL_error(L, "the pattern has no valid code");
  return code;
}
"#,
    ),
    (
        "  Pattern *p = getpattern(L, 1);\n  printktable(L, 1);\n  if (p->code == NULL)  /* not compiled yet? */\n    prepcompile(L, p, 1);\n  printpatt(p->code);\n",
        "  getpattern(L, 1);\n  printktable(L, 1);\n  printpatt(getcode(L, getpattern(L, 1), 1));\n",
    ),
    (
        r#"static int lp_match (lua_State *L) {
  Capture capture[INITCAPSIZE];
  const char *r;
  size_t l;
  Pattern *p = (getpatt(L, 1, NULL), getpattern(L, 1));
  Instruction *code = (p->code != NULL) ? p->code : prepcompile(L, p, 1);
  const char *s = luaL_checklstring(L, SUBJIDX, &l);
  size_t i = initposition(L, l);
  int ptop = lua_gettop(L);
  luaL_argcheck(L, l < MAXINDT, SUBJIDX, "subject too long");
  lua_pushnil(L);  /* initialize subscache */
  lua_pushlightuserdata(L, capture);  /* initialize caplistidx */
  lua_getuservalue(L, 1);  /* initialize ktableidx */
  r = match(L, s, s + i, s + l, code, capture, ptop);
  if (r == NULL) {
    lua_pushnil(L);
    return 1;
  }
  return getcaptures(L, s, r, ptop);
}
"#,
        r#"typedef struct MatchCall {
  Instruction *code;
  const char *s;  /* subject */
  size_t l;  /* length of the subject */
  size_t i;  /* initial position */
  int ptop;
  int nresults;
} MatchCall;

static void matchcall (lua_State *L, void *ud) {
  MatchCall *call = (MatchCall *)ud;
  Capture capture[INITCAPSIZE];
  const char *s = call->s;
  const char *r;
  weavon_lpeg_running(L)->captures.items = capture;
  r = match(L, s, s + call->i, s + call->l, call->code, capture, call->ptop);
  if (r == NULL) {
    lua_pushnil(L);
    call->nresults = 1;
  }
  else
    call->nresults = getcaptures(L, s, r, call->ptop);
}

static int lp_match (lua_State *L) {
  WeavonLpegMatch m;
  MatchCall call;
  Pattern *p = (getpatt(L, 1, NULL), getpattern(L, 1));
  getcode(L, p, 1);  /* LPeg compiles before it checks the other arguments */
  lua_pop(L, 1);
  call.s = luaL_checklstring(L, SUBJIDX, &call.l);
  call.i = initposition(L, call.l);
  call.ptop = lua_gettop(L);
  luaL_argcheck(L, call.l < MAXINDT, SUBJIDX, "subject too long");
  lua_pushnil(L);  /* initialize subscache */
  call.code = getcode(L, p, 1);  /* fills the slot 'caplistidx' */
  if (lua_getuservalue(L, 1) != LUA_TTABLE)  /* initialize ktableidx */
    luaL_error(L, "the pattern has no valid table of values");
  m.code = weavon_lpeg_object(L, caplistidx(call.ptop));
  m.subject = weavon_lpeg_object(L, SUBJIDX);
  m.ktable = weavon_lpeg_object(L, ktableidx(call.ptop));
  weavon_lpeg_run(L, &m, matchcall, &call);
  return call.nresults;
}
"#,
    ),
    (
        "int lp_gc (lua_State *L) {\n  Pattern *p = getpattern(L, 1);\n  freecode(L, p);  /* delete code block */\n  return 0;\n}\n\n\n",
        "",
    ),
    ("  {\"__gc\", lp_gc},\n", ""),
    (
        r#"    if (n > 0)
      tree = nd = newtree(L, 2 * n - 1);
    else {  /* negative: code it as !(-n) */
      n = -n;
      tree = newtree(L, 2 * n);
"#,
        r#"    if (n > 0)
      tree = nd = newtree(L, 2 * (lua_Integer)n - 1);
    else {  /* negative: code it as !(-n) */
      lua_Integer count = -(lua_Integer)n;
      tree = newtree(L, 2 * count);
      n = (int)count;
"#,
    ),
    (
        "        tree = newtree(L, 2 * (slen - 1) + 1);\n",
        r#"        lua_Integer n = (slen < (size_t)MAXTREESIZE) ? (lua_Integer)slen
                                                      : MAXTREESIZE;
        tree = newtree(L, 2 * n - 1);
"#,
    ),
    (
        "    TTree *tree = newtree(L, (n + 1) * (size1 + 1));\n",
        "    TTree *tree = newtree(L, ((lua_Integer)n + 1) * (size1 + 1));\n",
    ),
    (
        r#"    n = -n;
    /* size = (choice + seq + tree1 + true) * n, but the last has no seq */
    tree = newtree(L, n * (size1 + 3) - 1);
"#,
        r#"    /* size = (choice + seq + tree1 + true) * n, but the last has no seq */
    lua_Integer count = -(lua_Integer)n;
    tree = newtree(L, count * (size1 + 3) - 1);
    n = (int)count;
"#,
    ),
    (
        "    size += 2 + getsize(L, -1);  /* add 'TRule + TXInfo + rule' to size */\n",
        r#"    size += 2 + getsize(L, -1);  /* add 'TRule + TXInfo + rule' to size */
    if (size > MAXTREESIZE)
      luaL_error(L, "pattern too large");
"#,
    ),
    (
        "#include \"lptree.h\"\n#include \"lpcset.h\"\n",
        r#"#include "lptree.h"
#include "lpcset.h"
#include "weavon_lpeg.h"


static WEAVON_TLS WeavonLpegWalk weavon_walk;

static void weavon_charge_nodes (lua_State *L, lua_Integer nodes) {
  size_t bytes = (size_t)nodes * sizeof(TTree);
  if (bytes >= 4096u)
    weavon_charge_work(L, (unsigned int)(bytes >> WEAVON_BYTE_STEP_SHIFT));
}

static int toodeep (int cost) {
  char here;
  size_t left = weavon_stack_left(&here);
  if (left != SIZE_MAX)
    return left < WEAVON_LPEG_RESERVE;
  return weavon_walk.cost > WEAVON_LPEG_MAXDEPTH - cost;
}


size_t weavon_lpeg_stacklow (void) {
  char here;
  size_t left = weavon_stack_left(&here);
  return left == SIZE_MAX ? 0 : (size_t)(uintptr_t)&here - left;
}


WeavonLpegWalk weavon_lpeg_begin (lua_State *L) {
  WeavonLpegWalk saved = weavon_walk;
  weavon_walk.L = L;
  weavon_walk.cost = 0;
  weavon_walk.stop = WEAVON_LPEG_GO;
  return saved;
}


static void raisestop (lua_State *L, WeavonLpegStop stop) {
  if (stop == WEAVON_LPEG_DEEP)
    luaL_error(L, "pattern nesting too deep");
  else if (stop == WEAVON_LPEG_LIMIT)
    weavon_throw_stopped(L);
}


void weavon_lpeg_raise_stop (lua_State *L) {
  raisestop(L, weavon_walk.stop);
}


void weavon_lpeg_end (lua_State *L, WeavonLpegWalk saved) {
  WeavonLpegStop stop = weavon_walk.stop;
  weavon_walk = saved;
  raisestop(L, stop);
}


int weavon_lpeg_descend (void) {
  if (weavon_walk.stop != WEAVON_LPEG_GO)
    return 0;
  if (toodeep(1))
    weavon_walk.stop = WEAVON_LPEG_DEEP;
  else if (((++weavon_poll_counter) & WEAVON_POLL_MASK) == 0u &&
           weavon_charge_work_quiet(weavon_walk.L, WEAVON_POLL_STEPS))
    weavon_walk.stop = WEAVON_LPEG_LIMIT;
  else {
    weavon_walk.cost++;
    return 1;
  }
  return 0;
}


void weavon_lpeg_descend_or_raise (lua_State *L, int cost) {
  if (toodeep(cost))
    weavon_walk.stop = WEAVON_LPEG_DEEP;
  weavon_lpeg_raise_stop(L);
  WEAVON_POLL(L);
  weavon_walk.cost += cost;
}


void weavon_lpeg_leave (int cost) {
  weavon_walk.cost -= cost;
}


static int walkcheck (lua_State *L, TTree *tree, int pred) {
  WeavonLpegWalk saved = weavon_lpeg_begin(L);
  int result = checkaux(tree, pred);
  weavon_lpeg_end(L, saved);
  return result;
}


static int walkint (lua_State *L, int (*f) (TTree *tree), TTree *tree) {
  WeavonLpegWalk saved = weavon_lpeg_begin(L);
  int result = f(tree);
  weavon_lpeg_end(L, saved);
  return result;
}


/*
** Lua runs the message handler of an error on the C stack of the error,
** before it unwinds that stack. So the walk runs in a protected call, and
** this frame raises the error again. The handler then runs on the C stack
** of the caller of LPeg.
*/
static void walkprotected (lua_State *L, void (*f) (lua_State *L, void *ud),
                           void *ud) {
  WeavonLpegWalk saved = weavon_lpeg_begin(L);
  if (weavon_call_without_gc(L, f, ud) != LUA_OK) {
    weavon_walk = saved;
    lua_error(L);
  }
  weavon_lpeg_end(L, saved);
}
"#,
    ),
    (
        "static void finalfix (lua_State *L, int postable, TTree *g, TTree *t) {\n",
        r#"static void finalfix_walk (lua_State *L, int postable, TTree *g, TTree *t);

static void finalfix (lua_State *L, int postable, TTree *g, TTree *t) {
  weavon_lpeg_descend_or_raise(L, 1);
  finalfix_walk(L, postable, g, t);
  weavon_lpeg_leave(1);
}

typedef struct FixWalk {
  int postable;
  TTree *g;
  TTree *t;
} FixWalk;

static void fixwalk (lua_State *L, void *ud) {
  FixWalk *walk = (FixWalk *)ud;
  finalfix(L, walk->postable, walk->g, walk->t);
}

static void finalfix_walk (lua_State *L, int postable, TTree *g, TTree *t) {
"#,
    ),
    (
        "static void correctkeys (TTree *tree, int n) {\n",
        r#"static void correctkeys_walk (TTree *tree, int n);

static void correctkeys (TTree *tree, int n) {
  if (weavon_lpeg_descend()) {
    correctkeys_walk(tree, n);
    weavon_lpeg_leave(1);
  }
}

static void correctkeys_walk (TTree *tree, int n) {
"#,
    ),
    (
        "static int checkloops (TTree *tree) {\n",
        r#"static int checkloops_walk (TTree *tree);

static int checkloops (TTree *tree) {
  int result;
  if (!weavon_lpeg_descend())
    return 0;
  result = checkloops_walk(tree);
  weavon_lpeg_leave(1);
  return result;
}

static int checkloops_walk (TTree *tree) {
"#,
    ),
    (
        "static int verifyrule (lua_State *L, TTree *tree, unsigned short *passed,\n                                     int npassed, int nb) {\n",
        r#"static int verifyrule_walk (lua_State *L, TTree *tree,
                            unsigned short *passed, int npassed, int nb);

static int verifyrule (lua_State *L, TTree *tree, unsigned short *passed,
                                     int npassed, int nb) {
  int result;
  weavon_lpeg_descend_or_raise(L, 1);
  result = verifyrule_walk(L, tree, passed, npassed, nb);
  weavon_lpeg_leave(1);
  return result;
}

static int verifyrule_walk (lua_State *L, TTree *tree,
                            unsigned short *passed, int npassed, int nb) {
"#,
    ),
    (
        "  else if (nofail(t1) || t2->tag == TFalse)\n",
        "  else if (walkcheck(L, t1, PEnofail) || t2->tag == TFalse)\n",
    ),
    (
        "    if (nullable(tree1))\n",
        "    if (walkcheck(L, tree1, PEnullable))\n",
    ),
    (
        "  int n = fixedlen(tree1);\n",
        "  int n = walkint(L, fixedlen, tree1);\n",
    ),
    (
        "  luaL_argcheck(L, !hascaptures(tree1), 1, \"pattern have captures\");\n",
        "  luaL_argcheck(L, !walkint(L, hascaptures, tree1), 1, \"pattern have captures\");\n",
    ),
    (
        "    correctkeys(t2, n1);  /* correction for indices from p2 */\n",
        r#"    {  /* correction for indices from p2 */
      WeavonLpegWalk saved = weavon_lpeg_begin(L);
      correctkeys(t2, n1);
      weavon_lpeg_end(L, saved);
    }
"#,
    ),
    (
        "  correctkeys(stree, n);\n",
        r#"  {
    WeavonLpegWalk saved = weavon_lpeg_begin(L);
    correctkeys(stree, n);
    weavon_lpeg_end(L, saved);
  }
"#,
    ),
    (
        "  finalfix(L, frule - 1, g, sib1(g));\n",
        r#"  {
    FixWalk walk = {frule - 1, g, sib1(g)};
    walkprotected(L, fixwalk, &walk);
  }
"#,
    ),
    (
        "static void verifygrammar (lua_State *L, TTree *grammar) {\n  unsigned short passed[MAXRULES];\n  TTree *rule;\n",
        r#"static void verifygrammar_walk (lua_State *L, void *ud);

static void verifygrammar (lua_State *L, TTree *grammar) {
  walkprotected(L, verifygrammar_walk, grammar);
}

static void verifygrammar_walk (lua_State *L, void *ud) {
  TTree *grammar = (TTree *)ud;
  unsigned short passed[MAXRULES];
  TTree *rule;
"#,
    ),
    (
        r#"static Instruction *prepcompile (lua_State *L, Pattern *p, int idx) {
  lua_getuservalue(L, idx);  /* push 'ktable' (may be used by 'finalfix') */
  finalfix(L, 0, NULL, p->tree);
  lua_pop(L, 1);  /* remove 'ktable' */
  return compile(L, p, idx, getsize(L, idx));
"#,
        r#"typedef struct CompileWalk {
  Pattern *p;
  int idx;
  Instruction *code;
} CompileWalk;

static void compilewalk (lua_State *L, void *ud) {
  CompileWalk *walk = (CompileWalk *)ud;
  lua_getuservalue(L, walk->idx);  /* push 'ktable' (may be used by 'finalfix') */
  finalfix(L, 0, NULL, walk->p->tree);
  lua_pop(L, 1);  /* remove 'ktable' */
  walk->code = compile(L, walk->p, walk->idx, getsize(L, walk->idx));
}

static Instruction *prepcompile (lua_State *L, Pattern *p, int idx) {
  CompileWalk walk = {p, idx, NULL};
  walkprotected(L, compilewalk, &walk);
  return walk.code;
"#,
    ),
    (
        "    finalfix(L, 0, NULL, tree);\n",
        r#"    FixWalk walk = {0, NULL, tree};
    walkprotected(L, fixwalk, &walk);
"#,
    ),
    (
        "static void correctassociativity (TTree *tree) {\n  TTree *t1 = sib1(tree);\n  assert(tree->tag == TChoice || tree->tag == TSeq);\n  while (t1->tag == tree->tag) {\n",
        "static void correctassociativity (lua_State *L, TTree *tree) {\n  TTree *t1 = sib1(tree);\n  assert(tree->tag == TChoice || tree->tag == TSeq);\n  while (t1->tag == tree->tag) {\n    weavon_charge_nodes(L, t1->u.ps);\n",
    ),
    (
        "      correctassociativity(t);\n",
        "      correctassociativity(L, t);\n",
    ),
    (
        "  for (i = 1; i <= n1; i++) {\n    lua_rawgeti(L, idx1, i);\n",
        "  for (i = 1; i <= n1; i++) {\n    WEAVON_POLL(L);\n    lua_rawgeti(L, idx1, i);\n",
    ),
    (
        "  while (l--) {\n    setchar(buff, (byte)(*s));\n",
        "  while (l--) {\n    WEAVON_POLL(L);\n    setchar(buff, (byte)(*s));\n",
    ),
    (
        "  for (arg = 1; arg <= top; arg++) {\n    int c;\n",
        "  for (arg = 1; arg <= top; arg++) {\n    int c;\n    WEAVON_POLL(L);\n",
    ),
    (
        "    for (c = (byte)r[0]; c <= (byte)r[1]; c++)\n      setchar(buff, c);\n",
        "    for (c = (byte)r[0]; c <= (byte)r[1]; c++) {\n      WEAVON_POLL(L);\n      setchar(buff, c);\n    }\n",
    ),
    (
        "  while (lua_next(L, arg) != 0) {\n",
        "  while (lua_next(L, arg) != 0) {\n    WEAVON_POLL(L);\n",
    ),
];

const LPVM_C: Patches = &[
    (
        "        cs.reclevel = 0; cs.L = L;\n",
        "        cs.reclevel = 0; cs.L = L;\n        cs.stacklow = weavon_lpeg_stacklow();\n",
    ),
    (
        "#include \"lauxlib.h\"\n",
        "#include \"lauxlib.h\"\n#include \"weavon_poll.h\"\n#include \"weavon_lpeg.h\"\n",
    ),
    (
        "    newc = (Capture *)lua_newuserdata(L, newsize * sizeof(Capture));\n    memcpy(newc, capture, captop * sizeof(Capture));\n    *capsize = newsize;\n    lua_replace(L, caplistidx(ptop));\n    return newc;\n",
        "    newc = (Capture *)weavon_lpeg_grow(L, &weavon_lpeg_running(L)->captures, (size_t)captop * sizeof(Capture), (size_t)newsize * sizeof(Capture));\n    *capsize = newsize;\n    return newc;\n",
    ),
    (
        "#define getstackbase(L, ptop)\t((Stack *)lua_touserdata(L, stackidx(ptop)))\n",
        "#define getstackbase(L, ptop)\t((Stack *)weavon_lpeg_running(L)->stack.items)\n",
    ),
    (
        "  newstack = (Stack *)lua_newuserdata(L, newn * sizeof(Stack));\n  memcpy(newstack, stack, n * sizeof(Stack));\n  lua_replace(L, stackidx(ptop));\n",
        "  newstack = (Stack *)weavon_lpeg_grow(L, &weavon_lpeg_running(L)->stack, (size_t)n * sizeof(Stack), (size_t)newn * sizeof(Stack));\n",
    ),
    (
        "  lua_pushlightuserdata(L, stackbase);\n  for (;;) {\n",
        "  lua_pushlightuserdata(L, stackbase);\n  weavon_lpeg_running(L)->stack.items = stackbase;\n  for (;;) {\n    WEAVON_POLL(L);\n",
    ),
    (
        "      case ISpan: {\n        for (; s < e; s++) {\n",
        "      case ISpan: {\n        for (; s < e; s++) {\n          WEAVON_POLL(L);\n",
    ),
];

const LPVM_H: Patches = &[(
    "#define utf_to(inst)\t(((inst)->i.aux2.key << 8) | (inst)->i.aux1)\n",
    "#define utf_to(inst)\t(((inst)->i.aux2.key * 256) | (inst)->i.aux1)\n",
)];

const LPCAP_H: Patches = &[(
    "  int reclevel;  /* recursion level */\n} CapState;\n",
    "  int reclevel;  /* recursion level */\n  size_t stacklow;  /* lowest address of the C stack, or 0 */\n} CapState;\n",
)];

const LPCAP_C: Patches = &[
    (
        "    cs.ocap = cs.cap = capture; cs.L = L; cs.reclevel = 0;\n",
        "    cs.ocap = cs.cap = capture; cs.L = L; cs.reclevel = 0;\n    cs.stacklow = weavon_lpeg_stacklow();\n",
    ),
    (
        "#include \"lauxlib.h\"\n",
        "#include \"lauxlib.h\"\n#include \"weavon_poll.h\"\n#include \"weavon_lpeg.h\"\n",
    ),
    (
        "#define getfromktable(cs,v)\tlua_rawgeti((cs)->L, ktableidx((cs)->ptop), v)\n",
        "#define getfromktable(cs,v)\tweavon_lpeg_getvalue((cs)->L, v)\n",
    ),
    (
        "  fmt = lua_tolstring(cs->L, updatecache(cs, cs->cap->idx), &len);\n",
        "  int idx = cs->cap->idx;\n  fmt = lua_tolstring(cs->L, updatecache(cs, idx), &len);\n",
    ),
    (
        "        cs->cap = curr;  /* continue from where it stopped */\n",
        "        cs->cap = curr;  /* continue from where it stopped */\n        /* the nested capture can run a script that frees the format */\n        fmt = lua_tolstring(cs->L, updatecache(cs, idx), &len);\n",
    ),
    (
        "  if (cs->reclevel++ > MAXRECLEVEL)\n    return luaL_error(L, \"subcapture nesting too deep\");\n",
        "  if (cs->reclevel++ > MAXRECLEVEL || weavon_lpeg_short(cs->stacklow))\n    return luaL_error(L, \"subcapture nesting too deep\");\n  WEAVON_POLL(L);\n",
    ),
    (
        "  Capture *capture = (Capture *)lua_touserdata(L, caplistidx(ptop));\n",
        "  Capture *capture = (Capture *)weavon_lpeg_running(L)->captures.items;\n",
    ),
    (
        "  if (addextra || n == 0) {  /* need extra? */\n    lua_pushlstring(",
        "  if (addextra || n == 0) {  /* need extra? */\n    luaL_checkstack(cs->L, 1, \"too many captures\");\n    lua_pushlstring(",
    ),
    (
        "      lua_pushvalue(cs->L, -(n - idx + 1));  /* get selected capture */\n",
        "      luaL_checkstack(cs->L, 1, \"too many captures\");\n      lua_pushvalue(cs->L, -(n - idx + 1));  /* get selected capture */\n",
    ),
    (
        "static Capture *findopen (Capture *cap) {\n  int n = 0;  /* number of closes waiting an open */\n  for (;;) {\n    cap--;\n    if (isclosecap(cap)) n++;  /* one more open to skip */\n    else if (isopencap(cap))\n      if (n-- == 0) return cap;\n",
        "static Capture *findopen (lua_State *L, Capture *cap) {\n  Capture *last = cap;\n  int n = 0;  /* number of closes waiting an open */\n  for (;;) {\n    cap--;\n    if (isclosecap(cap)) n++;  /* one more open to skip */\n    else if (isopencap(cap))\n      if (n-- == 0) {\n        weavon_lpeg_polls(L, (size_t)(last - cap));\n        return cap;\n      }\n",
    ),
    (
        "      cap = findopen(cap);  /* skip nested captures */\n",
        "      cap = findopen(L, cap);  /* skip nested captures */\n",
    ),
    (
        "  Capture *open = findopen(close);  /* get open group capture */\n",
        "  Capture *open = findopen(L, close);  /* get open group capture */\n",
    ),
    (
        "        if (n-- == 0) break;\n    }\n    cs->cap = cap + 1;  /* + 1 to skip last close */\n",
        "        if (n-- == 0) break;\n    }\n    weavon_lpeg_polls(cs->L, (size_t)(cap - cs->cap));\n    cs->cap = cap + 1;  /* + 1 to skip last close */\n",
    ),
    (
        "      ;  /* skip captures inside current one */\n    cs->cap = next;\n",
        "      ;  /* skip captures inside current one */\n    weavon_lpeg_polls(cs->L, (size_t)(next - cap));\n    cs->cap = next;\n",
    ),
    (
        "  Capture *cap = ref;\n  while (cap-- > cs->ocap) {  /* repeat until end of list */\n",
        "  Capture *cap = ref;\n  size_t steps = 0;\n  while (cap-- > cs->ocap) {  /* repeat until end of list */\n    steps++;\n",
    ),
    (
        "        lua_pop(L, 2);  /* remove reference name and group name */\n        return cap;\n",
        "        lua_pop(L, 2);  /* remove reference name and group name */\n        weavon_lpeg_polls(L, steps);\n        return cap;\n",
    ),
    (
        "  luaL_error(L, \"back reference '%s' not found\", lua_tostring(L, -1));\n",
        "  weavon_lpeg_polls(L, steps);\n  luaL_error(L, \"back reference '%s' not found\", lua_tostring(L, -1));\n",
    ),
    (
        "  lua_newtable(L);\n  while (capinside(head, cs->cap)) {\n",
        "  lua_newtable(L);\n  while (capinside(head, cs->cap)) {\n    WEAVON_POLL(L);\n",
    ),
    (
        "    int i;\n    for (i = id; i <= otop; i++)\n      lua_remove(L, id);  /* remove old dynamic captures */\n    *rem = otop - id + 1;  /* total number of dynamic captures removed */\n",
        "    *rem = otop - id + 1;  /* total number of dynamic captures removed */\n    lua_rotate(L, id, -*rem);\n    lua_pop(L, *rem);\n",
    ),
    (
        "  for (i = 0; i < len; i++) {  /* traverse format string */\n",
        "  weavon_lpeg_polls(cs->L, len);\n  for (i = 0; i < len; i++) {  /* traverse format string */\n",
    ),
    (
        "  Capture *head = cs->cap++;\n  while (capinside(head, cs->cap)) {\n    Capture *cap = cs->cap;\n",
        "  Capture *head = cs->cap++;\n  size_t steps = 0;\n  while (capinside(head, cs->cap)) {\n    Capture *cap = cs->cap;\n    steps++;\n",
    ),
    (
        "  /* add last piece of text */\n",
        "  weavon_lpeg_polls(cs->L, steps);\n  /* add last piece of text */\n",
    ),
    (
        "    case Cstring:\n      stringcap(b, cs);  /* add capture directly to buffer */\n      return 1;\n    case Csubst:\n      substcap(b, cs);  /* add capture directly to buffer */\n      return 1;\n",
        "    case Cstring: case Csubst: {\n      if (weavon_lpeg_short(cs->stacklow))\n        return luaL_error(cs->L, \"subcapture nesting too deep\");\n      if (captype(cs->cap) == Cstring)\n        stringcap(b, cs);  /* add capture directly to buffer */\n      else\n        substcap(b, cs);  /* add capture directly to buffer */\n      return 1;\n    }\n",
    ),
];
