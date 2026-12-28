#!/usr/bin/env python3
"""The linker of the arm64 macOS `dist` program, which finds its system functions at their first call.

    lazy_link.py CC_ARGUMENT...

At the start of a program, dyld looks up each import. A conversion calls few of
them, so `weavon` gets a stub that finds the function at its first call.
"""

from __future__ import annotations

import ctypes
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

RESOLVER = Path(__file__).resolve().with_name("lazy_imports.c")

HOT = {"memcpy", "memmove", "memcmp", "memset", "bzero", "strlen", "malloc", "free", "realloc"}
RESOLVER_CALLS = {"dlopen", "dlsym", "__error", "write", "abort"}
# These functions use the registers or the stack frame of their caller in their own way.
OWN_CALL_RULES = {
    "setjmp", "_setjmp", "sigsetjmp", "longjmp", "_longjmp", "siglongjmp", "vfork", "__chkstk_darwin", "_tlv_bootstrap",
}
# A signal handler or a failed check of the stack can call these functions while its thread holds the lock of dyld. A
# lookup then stops the program.
SIGNAL_SAFE = {
    "_exit", "close", "dup", "dup2", "fcntl", "kill", "mprotect", "open", "openat", "pipe", "read", "readlink",
    "sigaction", "sigaddset", "sigaltstack", "sigemptyset", "signal", "unlink", "waitpid", "writev",
    "pthread_self", "pthread_get_stackaddr_np", "pthread_get_stacksize_np", "__stack_chk_fail",
}
# The Rust standard library calls these functions between `fork` and the start of the new program, where POSIX does not
# permit `dlopen`.
FORKED_CHILD = {
    "fork", "execvp", "_NSGetEnviron", "chdir", "chroot", "setgid", "setgroups", "setpgid", "setsid", "setuid",
}
EAGER = HOT | RESOLVER_CALLS | OWN_CALL_RULES | SIGNAL_SAFE | FORKED_CHILD

RTLD_NOLOAD, RTLD_FIRST = 0x10, 0x100


def strong_imports(program: Path) -> set[str]:
    """A weak import is not in the result, because the program compares its address with null."""
    listing = subprocess.run(["nm", "-mu", str(program)], check=True, capture_output=True, text=True).stdout
    return set(re.findall(r"^ *\(undefined\) external _(\S+) \(from libSystem\)$", listing, flags=re.M))


def deferred_functions(symbols: set[str]) -> dict[str, str]:
    """Each function that can wait for its first call, with its library in /usr/lib/system.

    A data symbol is not in the result, because a program reads it without a
    call. A lookup in one library needs fewer instructions than a lookup in all
    libraries of libSystem.
    """
    system = ctypes.CDLL("/usr/lib/libSystem.B.dylib", RTLD_NOLOAD | RTLD_FIRST)
    system._dyld_get_image_name.restype = ctypes.c_char_p
    system._dyld_get_image_header.restype = ctypes.c_void_p
    system.getsectiondata.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_void_p]
    system.getsectiondata.restype = ctypes.c_void_p
    system.dlsym.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    system.dlsym.restype = ctypes.c_void_p
    handles, code = {}, []
    for image in range(system._dyld_image_count()):
        path = os.fsdecode(system._dyld_get_image_name(image))
        if path.startswith("/usr/lib/system/"):
            size = ctypes.c_ulong()
            start = system.getsectiondata(system._dyld_get_image_header(image), b"__TEXT", b"__text", ctypes.byref(size)) or 0
            code.append(range(start, start + size.value))
            handles[path] = ctypes.CDLL(path, RTLD_NOLOAD | RTLD_FIRST)._handle
    found = {}
    for symbol in symbols - EAGER:
        address = system.dlsym(system._handle, symbol.encode()) or 0
        if any(address in text for text in code):
            owners = (path for path, handle in handles.items() if system.dlsym(handle, symbol.encode()) == address)
            found[symbol] = next(owners, "/usr/lib/libSystem.B.dylib")
    return found


def assembly(functions: dict[str, str]) -> str:
    for name in functions:
        if not re.fullmatch(r"[A-Za-z0-9_.$]+", name):
            raise ValueError(f"the assembly file cannot hold the function name {name!r}")
    names, libraries = sorted(functions), sorted(set(functions.values()))
    strings, offsets = "", {}
    for text in [*names, *libraries]:
        offsets[text] = len(strings)
        strings += f"{text}\0"
    lines = [".text", ".p2align 2"]
    for index, name in enumerate(names):
        lines += [f".private_extern _{name}", f"_{name}:", f"mov w17, #{index}", "b _weavon_lazy_call"]
    constants = {
        "_weavon_lazy_count": [f".long {len(names)}"],
        "_weavon_lazy_imports": [f".short {offsets[name]}, {libraries.index(functions[name])}" for name in names],
        "_weavon_lazy_libraries": [f".short {offsets[library]}" for library in libraries],
        "_weavon_lazy_strings": [f'.asciz "{text}"' for text in strings.split("\0")[:-1]],
    }
    lines += [".section __TEXT,__const", ".p2align 2"]
    for table, rows in constants.items():
        lines += [f".private_extern {table}", f"{table}:", *rows]
    for table, count in (("_weavon_lazy_functions", len(names)), ("_weavon_lazy_handles", len(libraries))):
        lines += [f".private_extern {table}", f".zerofill __DATA,__bss,{table},{8 * max(count, 1)},3"]
    return "\n".join(lines) + "\n"


def link(arguments: list[str], functions: dict[str, str]) -> int:
    with tempfile.TemporaryDirectory(prefix="weavon-lazy-") as folder:
        stubs = Path(folder) / "stubs.s"
        stubs.write_text(assembly(functions), encoding="utf-8")
        # A plain `-Oz` also goes to the linker, and lld refuses it.
        return subprocess.run(["cc", *arguments, "-Xclang", "-Oz", str(RESOLVER), str(stubs)]).returncode


def linker_command(arguments: list[str]) -> list[str]:
    """The linker command of `cc`, which reads response files and uses the last `-o`."""
    plan = subprocess.run(["cc", "-###", *arguments], capture_output=True, text=True).stderr
    commands = [re.findall(r'"((?:[^"\\]|\\.)*)"', line) for line in plan.splitlines() if line.startswith(' "')]
    link = next((command for command in commands if "-cc1" not in command), [])
    return [re.sub(r"\\(.)", r"\1", argument) for argument in link]


def program_path(arguments: list[str]) -> Path | None:
    command = linker_command(arguments)
    if "-o" not in command or {"-dylib", "-bundle", "-r", "-preload"} & {*arguments, *command}:
        return None
    program = Path(command[command.index("-o") + 1])
    is_weavon = re.fullmatch(r"weavon(-[^.]+)?", program.name)
    return program if is_weavon and program.parent.is_dir() and not program.is_dir() else None


def main(arguments: list[str]) -> int:
    program = program_path(arguments)
    if program is None:
        return subprocess.run(["cc", *arguments]).returncode
    # The linker writes the file name into the signature, so only the folder is temporary.
    with tempfile.TemporaryDirectory(prefix=".weavon-lazy-", dir=program.parent) as folder:
        linked = Path(folder) / program.name
        output = [*arguments, "-o", str(linked)]
        code = link(output, {}) or link(output, deferred_functions(strong_imports(linked)))
        if code == 0:
            linked.replace(program)
        return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
