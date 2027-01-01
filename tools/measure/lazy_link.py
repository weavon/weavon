#!/usr/bin/env python3
"""The linker of the arm64 macOS `dist` program, which finds its system functions at their first call.

    lazy_link.py CC_ARGUMENT...

At the start of a program, dyld looks up each import. A conversion calls few of
them, so `weavon` gets a stub that finds the function at its first call.

The kernel loads a page of code at its first use. So the functions that
`function_order.txt` names are next to each other at the start of the code.

The program has no unwind tables. A panic stops it, and an error of Lua returns
with `longjmp`. A build with `CARGO_PROFILE_DIST_DEBUG=true` keeps them.
"""

from __future__ import annotations

import ctypes
import os
import re
import struct
import subprocess
import sys
import tempfile
from bisect import bisect_right
from collections import defaultdict
from collections.abc import Iterable
from pathlib import Path

RESOLVER = Path(__file__).resolve().with_name("lazy_imports.c")
ORDER = RESOLVER.with_name("function_order.txt")
TEXT_START = 0x1_0000_0000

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

# A panic stops the program, and an error of Lua goes to its handler with `longjmp`. So no code reads these tables.
UNWIND_TABLES = ("__TEXT,__eh_frame", "__TEXT,__gcc_except_tab", "__LD,__compact_unwind")
NO_UNWIND = ("-fno-unwind-tables", "-fno-asynchronous-unwind-tables")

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


def stable_name(symbol: str) -> str:
    """The symbol without the parts that change from build to build.

    These are the hash of each crate, the suffixes of copies, and the crate at
    the end that compiled a generic function.
    """
    path, dot, suffix = symbol.partition(".")
    if not path.startswith("__R"):
        return path if suffix.isdigit() else symbol
    crates = list(re.finditer(r"Cs[0-9A-Za-z]+_(\d+)_?", path))
    if crates and crates[-1].end() + int(crates[-1][1]) == len(path):
        path = path[:crates[-1].start()]
    return re.sub(r"Cs[0-9A-Za-z]+_", "C_", path)


def code_symbols(program: Path) -> dict[int, list[str]]:
    """The names at each address of the code, in the order of the addresses."""
    listing = subprocess.run(["nm", "-n", str(program)], check=True, capture_output=True, text=True).stdout
    symbols = defaultdict(list)
    for address, name in re.findall(r"^([0-9a-f]{16}) [tT] (\S+)$", listing, flags=re.M):
        symbols[int(address, 16)].append(name)
    return symbols


def ordered_symbols(program: Path, names: Iterable[str]) -> list[str]:
    """The symbols of `program` with these stable names, each before the outlined functions that it calls first."""
    symbols, code = code_symbols(program), program.read_bytes()
    addresses, named = list(symbols), defaultdict(list)
    for address, here in symbols.items():
        for name in here:
            named[stable_name(name)].append(address)
    outlined = {address for address, here in symbols.items() if any(name.startswith("_OUTLINED_") for name in here)}
    order = dict.fromkeys(address for name in names for address in named[name])
    found: dict[int, None] = {}
    for start in order:
        waiting = [start]
        while waiting:
            function = waiting.pop()
            if function in found:
                continue
            found[function] = None
            after = bisect_right(addresses, function)
            end = addresses[after] if after < len(addresses) else function
            for (word,), at in zip(struct.iter_unpack("<I", code[function - TEXT_START:end - TEXT_START]), range(function, end, 4)):
                if word & 0x7C00_0000 == 0x1400_0000:
                    target = at + 4 * ((word & 0x3FF_FFFF ^ 0x200_0000) - 0x200_0000)
                    if target in outlined:
                        waiting.append(target)
    return [name for address in found for name in symbols[address]]


def keeps_unwind_tables() -> bool:
    return os.environ.get("CARGO_PROFILE_DIST_DEBUG") == "true"


def link(arguments: list[str], functions: dict[str, str], order: Iterable[str] = ()) -> int:
    with tempfile.TemporaryDirectory(prefix="weavon-lazy-") as folder:
        stubs, listed = Path(folder) / "stubs.s", Path(folder) / "order.txt"
        stubs.write_text(assembly(functions), encoding="utf-8")
        listed.write_text("".join(f"{name}\n" for name in order), encoding="utf-8")
        # A plain `-Oz` also goes to the linker, and lld refuses it.
        flags = ["-Xclang", "-Oz", *(() if keeps_unwind_tables() else NO_UNWIND)]
        return subprocess.run(["cc", *arguments, f"-Wl,-order_file,{listed}", *flags, str(RESOLVER), str(stubs)]).returncode


def without_unwind_tables(arguments: list[str], folder: Path) -> list[str]:
    """The arguments with a copy of each object file and archive that has no unwind tables."""
    if keeps_unwind_tables():
        return arguments
    linkers = [Path(argument.removeprefix("-fuse-ld=")) for argument in arguments if argument.startswith("-fuse-ld=/")]
    tool = linkers[-1].parent.with_name("rust-objcopy") if linkers else None
    if tool is None or not tool.is_file():
        return arguments
    removed = [f"--remove-section={section}" for section in UNWIND_TABLES]
    result = []
    for index, argument in enumerate(arguments):
        # The path after `-force_load` has this prefix.
        prefix = "-Wl," if argument.startswith("-Wl,/") else ""
        file = Path(argument.removeprefix(prefix))
        if file.suffix in {".o", ".a", ".rlib"} and file.is_file():
            copy = folder / str(index) / file.name
            copy.parent.mkdir()
            subprocess.run([tool, *removed, file, copy], check=True)
            argument = f"{prefix}{copy}"
        result.append(argument)
    return result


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
        output = [*without_unwind_tables(arguments, Path(folder)), "-o", str(linked)]
        code = link(output, {}) or link(
            output, deferred_functions(strong_imports(linked)), ordered_symbols(linked, ORDER.read_text().split())
        )
        if code == 0:
            linked.replace(program)
        return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
