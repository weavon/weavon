#ifndef weavon_lpeg_h
#define weavon_lpeg_h

#include <stdint.h>

#include "lua.h"
#include "weavon_poll.h"

#if defined(__OPTIMIZE__)
#define WEAVON_LPEG_RESERVE	(64 * 1024)
#else
#define WEAVON_LPEG_RESERVE	(128 * 1024)
#endif

#define WEAVON_LPEG_MAXDEPTH	3000

#define WEAVON_LPEG_GRAMMARCOST	32

#define WEAVON_LPEG_KTABLE_UV	1
#define WEAVON_LPEG_CODE_UV	2

typedef enum WeavonLpegStop {
  WEAVON_LPEG_GO,
  WEAVON_LPEG_DEEP,
  WEAVON_LPEG_LIMIT
} WeavonLpegStop;

typedef struct WeavonLpegWalk {
  lua_State *L;
  int cost;
  WeavonLpegStop stop;
} WeavonLpegWalk;

/* An array of a running match. 'bytes' is 0 for an array on the C stack. */
typedef struct WeavonLpegArray {
  void *items;
  size_t bytes;
} WeavonLpegArray;

/*
** A running match, in the C frame of 'lp_match'. The collector marks 'code',
** 'subject' and 'ktable' ('weavon_mark_matches').
*/
typedef struct WeavonLpegMatch {
  struct WeavonLpegMatch *outer;
  void *code;
  void *subject;
  void *ktable;
  WeavonLpegArray captures;
  WeavonLpegArray stack;
} WeavonLpegMatch;

extern WeavonLpegMatch *weavon_lpeg_running (lua_State *L);
extern void *weavon_lpeg_object (lua_State *L, int idx);
extern int weavon_lpeg_getvalue (lua_State *L, int key);
extern void weavon_lpeg_run (lua_State *L, WeavonLpegMatch *m,
                             void (*f) (lua_State *L, void *ud), void *ud);
extern void *weavon_lpeg_grow (lua_State *L, WeavonLpegArray *a, size_t used,
                               size_t bytes);
extern size_t weavon_stack_left (const void *at);
extern int weavon_call_without_gc (lua_State *L,
                                  void (*f) (lua_State *L, void *ud), void *ud);
extern int weavon_charge_work_quiet (lua_State *L, unsigned int steps);

size_t weavon_lpeg_stacklow (void);
WeavonLpegWalk weavon_lpeg_begin (lua_State *L);
void weavon_lpeg_raise_stop (lua_State *L);
void weavon_lpeg_end (lua_State *L, WeavonLpegWalk saved);
int weavon_lpeg_descend (void);
void weavon_lpeg_descend_or_raise (lua_State *L, int cost);
void weavon_lpeg_leave (int cost);

static inline int weavon_lpeg_short (size_t stacklow) {
  char here;
  return (size_t)(uintptr_t)&here - stacklow < WEAVON_LPEG_RESERVE;
}

static inline void weavon_lpeg_polls (lua_State *L, size_t steps) {
  size_t cost = ((weavon_poll_counter & WEAVON_POLL_MASK) + steps)
                / WEAVON_POLL_STEPS * WEAVON_POLL_STEPS;
  weavon_poll_counter += (unsigned int)steps;
  if (cost != 0)
    weavon_charge_work(L, (unsigned int)(cost < 100000000u ? cost : 100000000u));
}

#endif
