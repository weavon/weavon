#include <dlfcn.h>
#include <errno.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#pragma GCC visibility push(hidden)

struct import {
    uint16_t name;
    uint16_t library;
};

extern const char weavon_lazy_strings[];
extern const uint16_t weavon_lazy_libraries[];
extern const struct import weavon_lazy_imports[];
extern const uint32_t weavon_lazy_count;
extern _Atomic(void *) weavon_lazy_handles[];
extern _Atomic(void *) weavon_lazy_functions[];

static void *find(const struct import *import) {
    int before = errno;
    const char *name = weavon_lazy_strings + import->name;
    _Atomic(void *) *handle = &weavon_lazy_handles[import->library];
    void *library = atomic_load_explicit(handle, memory_order_acquire);
    if (!library) {
        const char *path = weavon_lazy_strings + weavon_lazy_libraries[import->library];
        library = dlopen(path, RTLD_LAZY | RTLD_NOLOAD | RTLD_FIRST);
        if (!library) library = RTLD_DEFAULT;
        atomic_store_explicit(handle, library, memory_order_release);
    }
    // A different macOS can have the function in a different library.
    void *function = dlsym(library, name);
    if (!function) function = dlsym(RTLD_DEFAULT, name);
    errno = before;
    return function;
}

const char *weavon_lazy_missing(uint32_t index) {
    const struct import *import = &weavon_lazy_imports[index];
    return find(import) ? NULL : weavon_lazy_strings + import->name;
}

void *weavon_lazy_resolve(uint32_t index) {
    const struct import *import = &weavon_lazy_imports[index];
    void *function = find(import);
    if (!function) {
        static const char start[] = "weavon: this macOS has no function ";
        const char *name = weavon_lazy_strings + import->name;
        write(STDERR_FILENO, start, sizeof start - 1);
        write(STDERR_FILENO, name, strlen(name));
        write(STDERR_FILENO, "\n", 1);
        abort();
    }
    atomic_store_explicit(&weavon_lazy_functions[index], function, memory_order_release);
    return function;
}

/// Each stub jumps here with its index in w17. The registers of the arguments,
/// the stack and the return address stay as the caller of the stub set them.
__attribute__((naked)) void weavon_lazy_call(void) {
    __asm__(
        "adrp x16, _weavon_lazy_functions@PAGE\n"
        "add x16, x16, _weavon_lazy_functions@PAGEOFF\n"
        "add x16, x16, x17, lsl #3\n"
        "ldar x16, [x16]\n"
        "cbz x16, 1f\n"
        "br x16\n"
        "1:\n"
        "stp x29, x30, [sp, #-224]!\n"
        "mov x29, sp\n"
        "stp x0, x1, [sp, #16]\n"
        "stp x2, x3, [sp, #32]\n"
        "stp x4, x5, [sp, #48]\n"
        "stp x6, x7, [sp, #64]\n"
        "str x8, [sp, #80]\n"
        "stp q0, q1, [sp, #96]\n"
        "stp q2, q3, [sp, #128]\n"
        "stp q4, q5, [sp, #160]\n"
        "stp q6, q7, [sp, #192]\n"
        "mov w0, w17\n"
        "bl _weavon_lazy_resolve\n"
        "mov x16, x0\n"
        "ldp q6, q7, [sp, #192]\n"
        "ldp q4, q5, [sp, #160]\n"
        "ldp q2, q3, [sp, #128]\n"
        "ldp q0, q1, [sp, #96]\n"
        "ldr x8, [sp, #80]\n"
        "ldp x6, x7, [sp, #64]\n"
        "ldp x4, x5, [sp, #48]\n"
        "ldp x2, x3, [sp, #32]\n"
        "ldp x0, x1, [sp, #16]\n"
        "ldp x29, x30, [sp], #224\n"
        "br x16");
}
