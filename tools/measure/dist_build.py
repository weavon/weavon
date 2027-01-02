#!/usr/bin/env python3
"""The build of the stripped `dist` weavon program for one target.

    dist_build.py build --target TARGET [--features next]

The recipe builds the standard library again, which needs the `rust-src`
component and options that the pinned compiler accepts only with
`RUSTC_BOOTSTRAP=1`.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Mapping

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import paths  # noqa: E402


@dataclass(frozen=True)
class SizeStep:
    """Code generation flags that make the program smaller on each target that starts with `prefix`.

    Fat LTO optimizes all crates together in the build of the program crate. A
    step with `lto_only` gives its flags only to that build. Steps that change
    package options in `std_args` have no extra compiler flags.
    """

    name: str
    prefix: str
    flags: tuple[str, ...] | Callable[[str], tuple[str, ...]] = ()
    lto_only: bool = False


def bundled_linkers(host: str) -> Path:
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    return Path(sysroot) / "lib/rustlib" / host / "bin/gcc-ld"


def apple_link_flags(target: str, ld: Path, sdks: list[Path]) -> tuple[str, ...]:
    """Use the first SDK that the Rust linker can read, starting with the selected SDK."""
    if not ld.is_file() or " " in str(ld):
        return ()
    link = [f"-fuse-ld={ld}", "-Wl,--icf=all,-fixup_chains"]
    arch, minimum = APPLE_ARCHS[target], DEPLOYMENT_TARGETS[target]
    with tempfile.TemporaryDirectory() as tmp:
        for sdk in [None, *sdks]:
            args = link if sdk is None else [*link, "-isysroot", str(sdk)]
            command = [
                "cc", "-arch", arch, f"-mmacosx-version-min={minimum}", *args,
                "-x", "c", "-", "-o", str(Path(tmp) / "probe"),
            ]
            probe = subprocess.run(command, input=b"int main(void) { return 0; }\n", capture_output=True)
            if probe.returncode == 0:
                return tuple(f"-Clink-arg={arg}" for arg in args)
    return ()


def apple_icf(target: str) -> tuple[str, ...]:
    """Fold identical functions when the bundled linker supports the macOS SDK."""
    if sys.platform != "darwin" or not shutil.which("cc"):
        return ()
    host = host_triple()
    if not host:
        return ()
    linker = bundled_linkers(host) / "ld64.lld"
    sdks = Path("/Library/Developer/CommandLineTools/SDKs")
    alternatives = [] if os.environ.get("SDKROOT") else sorted(sdks.glob("MacOSX*.*.sdk"), reverse=True)
    return apple_link_flags(target, linker, alternatives)


AARCH64_OUTLINER = ("-Cllvm-args=-homogeneous-prolog-epilog", "-Cllvm-args=-machine-outliner-reruns=1")
MERGE_FUNCTIONS = ("-Cllvm-args=-enable-global-merge-func",)
BLOCK_LAYOUT = ("-Cllvm-args=-apply-ext-tsp-for-size",)
# On Apple silicon, LLVM gives a larger alignment to a function that has a `cmp`
# and `csel` pair and no size attribute. The linker fills the space before the
# function. This value leaves out that alignment.
FUNCTION_ALIGNMENT = ("-Cllvm-args=-aarch64-code-layout-opt-enable=fcmp-fcsel",)
# Loop strength reduction stays on for x86-64 Linux, where most conversions need
# more instructions without it.
LOOP_SETUP = (
    "-Cllvm-args=-disable-machine-licm",
    "-Cllvm-args=-enable-load-pre=false",
    "-Cllvm-args=-split-spill-mode=size",
)
# The limit of the cost up to which an `#[inline]` function goes into a caller that
# has no "z" level. The default is a limit for speed. Conversions are slower with
# the lower limit in the build of each crate, so only LTO has this limit.
LTO_INLINE_HINTS = ("-Cllvm-args=-inlinehint-threshold=50",)
LTO_INLINE_COST = ("-Cllvm-args=-inline-threshold=0", "-Cllvm-args=-inlinehint-threshold=20")
SHORT_TAILS = ("-Cllvm-args=-tail-merge-size=1",)
# The functions that call Lua have code for an exception that goes through them. An
# error of Lua is a `longjmp`, so this code never runs. The compiler skips these passes
# in LTO, so each crate has them.
NO_LANDING_PADS = ("-Cpasses=function(lower-invoke,simplifycfg)",)
LTO_INLINE_STACK = ("-Cllvm-args=-inline-max-stacksize=512",)
LAZY_IMPORTS = (f"-Clinker={Path(__file__).resolve().with_name('lazy_link.py')}", "--cfg=weavon_lazy_imports")

SIZE_STEPS = (
    SizeStep("merge-functions", "aarch64-apple-darwin", MERGE_FUNCTIONS),
    SizeStep("merge-functions", "x86_64-unknown-linux-gnu", MERGE_FUNCTIONS),
    SizeStep("apple-icf", "aarch64-apple-darwin", apple_icf),
    SizeStep("apple-icf", "x86_64-apple-darwin", apple_icf),
    SizeStep("block-layout", "aarch64-apple-darwin", BLOCK_LAYOUT),
    SizeStep("block-layout", "x86_64-apple-darwin", BLOCK_LAYOUT),
    SizeStep("block-layout", "x86_64-pc-windows-msvc", BLOCK_LAYOUT),
    SizeStep("aarch64-outliner", "aarch64-", AARCH64_OUTLINER),
    SizeStep("share-generics", "aarch64-apple-darwin"),
    SizeStep("share-generics", "x86_64-unknown-linux-gnu"),
    SizeStep("small-std", "aarch64-apple-darwin"),
    SizeStep("small-std", "x86_64-unknown-linux-gnu"),
    SizeStep("apple-silicon-copies", "aarch64-apple-darwin", ("-Cllvm-args=-max-store-memcpy=2",)),
    SizeStep("function-alignment", "aarch64-apple-darwin", FUNCTION_ALIGNMENT),
    SizeStep("loop-setup", "aarch64-apple-darwin", (*LOOP_SETUP, "-Cllvm-args=-disable-lsr")),
    SizeStep("loop-setup", "x86_64-unknown-linux-gnu", LOOP_SETUP),
    SizeStep("lto-inline-hints", "aarch64-apple-darwin", LTO_INLINE_HINTS, lto_only=True),
    SizeStep("lto-inline-cost", "x86_64-unknown-linux-gnu", LTO_INLINE_COST, lto_only=True),
    SizeStep("short-tails", "aarch64-apple-darwin", SHORT_TAILS, lto_only=True),
    SizeStep("short-tails", "x86_64-unknown-linux-gnu", SHORT_TAILS, lto_only=True),
    SizeStep("lazy-imports", "aarch64-apple-darwin", LAZY_IMPORTS),
    SizeStep("no-landing-pads", "aarch64-apple-darwin", NO_LANDING_PADS),
    SizeStep("no-landing-pads", "x86_64-unknown-linux-gnu", NO_LANDING_PADS),
    SizeStep("lto-inline-stack", "aarch64-apple-darwin", LTO_INLINE_STACK, lto_only=True),
    SizeStep("lto-inline-stack", "x86_64-unknown-linux-gnu", LTO_INLINE_STACK, lto_only=True),
    SizeStep("marked-functions", "aarch64-apple-darwin"),
    SizeStep("marked-functions", "x86_64-unknown-linux-gnu"),
    SizeStep("shared-generics-crate", "aarch64-apple-darwin"),
    SizeStep("shared-generics-crate", "x86_64-unknown-linux-gnu"),
    SizeStep("outlined-alloc", "aarch64-apple-darwin"),
    SizeStep("outlined-alloc", "x86_64-unknown-linux-gnu"),
    SizeStep("inlined-mlua", "aarch64-apple-darwin"),
    SizeStep("inlined-mlua", "x86_64-unknown-linux-gnu"),
    SizeStep("no-cross-crate-copies", "aarch64-apple-darwin"),
    SizeStep("no-cross-crate-copies", "x86_64-unknown-linux-gnu"),
    SizeStep(
        "linux-frame-pointers",
        "x86_64-unknown-linux-gnu",
        ("-Cforce-frame-pointers=yes", "-Cllvm-args=-outliner-benefit-threshold=10"),
    ),
    SizeStep("x86-64-linux-outliner", "x86_64-unknown-linux-", ("-Cllvm-args=-enable-machine-outliner",)),
)


APPLE_ARCHS = {"aarch64-apple-darwin": "arm64", "x86_64-apple-darwin": "x86_64"}
DEPLOYMENT_TARGETS = {"aarch64-apple-darwin": "12.0", "x86_64-apple-darwin": "13.0"}


# `panic_abort` still runs the panic hook, which prints the message and exits with
# the code 62. The empty feature list leaves out the stack-trace code.
BUILD_STD = ("-Zbuild-std=std,panic_abort", "-Zbuild-std-features=")
STD_LEVELS = {"core": 3, "alloc": 3, "std": "s"}
HOT_CRATES = (
    "weavon-ast-core",
    "weavon-layout-core",
    "weavon-commonmark",
    "weavon-markdown-core",
    "weavon-html-reader",
    "weavon-tagsoup-core",
    "weavon-html-core",
    "weavon-latex-core",
    "weavon-latex-reader-core",
    "weavon-highlight-core",
    "weavon-alloc",
    "core",
    "alloc",
    "std",
    "hashbrown",
)
# In these crates, `#[cfg_attr(weavon_dist, optimize(speed))]` marks the functions that
# take most of the time of the speed suite or of a Lua filter. A marked function of
# `SPEED_CRATES` has no limit on its size, and one of `SIZE_CRATES` has the "s" level.
# Each other function has the "z" level.
SPEED_CRATES = (
    "weavon-core",
    "weavon-highlight-core",
    "weavon-latex",
    "weavon-latex-core",
    "weavon-layout-core",
    "weavon-markdown-writer",
)
SIZE_CRATES = (
    "weavon-archive",
    "weavon-ast",
    "weavon-commonmark-cold",
    "weavon-data",
    "weavon-docx",
    "weavon-highlight",
    "weavon-html",
    "weavon-html-reader",
    "weavon-latex-reader",
    "weavon-latex-reader-core",
    "weavon-lua",
    "weavon-markdown",
    "weavon-markdown-core",
)
MARKS = ("-Zcrate-attr=feature(optimize_attribute)", "--cfg=weavon_dist")
MARK_FLAGS = {
    **dict.fromkeys(SPEED_CRATES, (*MARKS, "-Cllvm-args=-inlinehint-threshold=150")),
    **dict.fromkeys(SIZE_CRATES, (*MARKS, "-Cllvm-args=-force-attribute=optsize")),
}
# A crate without optimization exports its copies of generic functions and of drop code,
# and the crates that depend on it link to them. An optimized crate compiles its own.
# These flags then optimize the crate like the others.
SHARED_CRATE = "weavon-ast-cold"
SHARED_FLAGS = (
    "-Zmir-opt-level=2",
    "-Cllvm-args=-force-attribute=minsize",
    "-Cllvm-args=-force-attribute=optsize",
    "-Cpasses=lto-pre-link<O2>",
)
# The crates without package flags get this one. It costs time in the crates of other
# projects, so they do not have it.
NO_CROSS_CRATE_COPIES = "-Zcross-crate-inline-threshold=never"
MIR_FLAGS = ("-Zinline-mir=yes",)
HOT_FLAGS = (*MIR_FLAGS, "-Zshare-generics=no")
NO_PANIC_POSITIONS = "-Zlocation-detail=none"

WINDOWS_LINK = ("/OPT:REF", "/OPT:ICF=5", "/INCREMENTAL:NO")
STATIC_CRT = "-Ctarget-feature=+crt-static"
C_RUNTIME_DLL = re.compile(r"(?:vcruntime|msvc[pr]|ucrtbase|api-ms-win-crt-).*", re.IGNORECASE)
# The largest page size of Linux on arm64. The kernel starts a program only when
# its LOAD segments align to the page size of the system.
ARM64_LINUX_PAGE = 65536


def steps_for(target: str) -> list[SizeStep]:
    return [step for step in SIZE_STEPS if target.startswith(step.prefix)]


def step_flags(target: str, without: str | None, lto_only: bool) -> list[str]:
    """The flags of the size steps of `target` with this `lto_only`, less the step named `without`."""
    flags = []
    for step in steps_for(target):
        if step.name != without and step.lto_only == lto_only:
            flags.extend(step.flags(target) if callable(step.flags) else step.flags)
    return flags


def rustflags(target: str, without: str | None = None) -> list[str]:
    return step_flags(target, without, lto_only=False)


def lto_args(target: str, without: str | None = None) -> list[str]:
    flags = step_flags(target, without, lto_only=True)
    if not flags:
        return []
    package = "--config=profile.dist.package.weavon-cli"
    args = [f"{package}.rustflags={json.dumps(flags)}"]
    # Cargo drops the `strip` option of the profile for a package that has its own options.
    if os.environ.get("CARGO_PROFILE_DIST_STRIP") != "false":
        args.append(f'{package}.strip="symbols"')
    return args


def host_triple() -> str | None:
    if shutil.which("rustc") is None:
        return None
    proc = subprocess.run(["rustc", "-vV"], capture_output=True, text=True)
    if proc.returncode != 0:
        return None
    for line in proc.stdout.splitlines():
        if line.startswith("host: "):
            return line.split("host: ", 1)[1].strip()
    return None


def musl_env(target: str, environ: Mapping[str, str]) -> dict[str, str]:
    name = target.replace("-", "_")
    tools = (f"CC_{name}", f"CARGO_TARGET_{name.upper()}_LINKER")
    return {tool: environ.get(tool, "musl-gcc") for tool in tools}


def link_flags(target: str, environ: Mapping[str, str], *, library: bool = False) -> list[str]:
    flags = []
    if target.endswith("-linux-musl"):
        flags.append(STATIC_CRT)
    if target == "aarch64-unknown-linux-musl":
        # `musl-gcc` asks for a dynamic loader also in this static program.
        flags += ["-Clink-arg=-Wl,--no-dynamic-linker", f"-Clink-arg=-Wl,-z,max-page-size={ARM64_LINUX_PAGE}"]
    if target.endswith("-windows-msvc"):
        flags.append(STATIC_CRT)
        flags += [f"-Clink-arg={flag}" for flag in WINDOWS_LINK]
        # Only the CLI delays loading Winsock until the first network call.
        if not library:
            flags += ["-Clink-arg=/DELAYLOAD:ws2_32.dll", "-Clink-arg=delayimp.lib"]
        if library or environ.get("CARGO_PROFILE_DIST_DEBUG") != "true":
            flags.append("-Clink-arg=/DEBUG:NONE")
    return flags


def remap_paths(root: Path, environ: Mapping[str, str]) -> str:
    cargo_home = environ.get("CARGO_HOME") or str(Path.home() / ".cargo")
    return f"--remap-path-prefix={cargo_home}/registry/src/= --remap-path-prefix={root}=w"


def library_rustflags(target: str, environ: Mapping[str, str]) -> str:
    flags = [environ.get("RUSTFLAGS", ""), *link_flags(target, environ, library=True)]
    if target.startswith("aarch64-"):
        flags.extend(AARCH64_OUTLINER)
    flags.append(remap_paths(ROOT, environ))
    return " ".join(flag for flag in flags if flag)


def build_env(root: Path, target: str, environ: Mapping[str, str], without: str | None = None) -> dict[str, str]:
    env = {"WEAVON_ZOPFLI": "1", "RUSTC_BOOTSTRAP": "1"}
    if target in DEPLOYMENT_TARGETS:
        env["MACOSX_DEPLOYMENT_TARGET"] = DEPLOYMENT_TARGETS[target]
    if target.endswith("-linux-musl"):
        env |= musl_env(target, environ)
    flags = [environ.get("RUSTFLAGS", ""), *link_flags(target, environ)]
    host = host_triple()
    if host and "-unknown-linux-" in target:
        env["WEAVON_DIST_LINK"] = "1"
        gcc_ld = bundled_linkers(host)
        if not (gcc_ld / "ld.lld").is_file():
            raise FileNotFoundError(f"the Rust toolchain has no linker {gcc_ld / 'ld.lld'}, which the dist build for {target} needs")
        flags.append(f"-C link-arg=-B{gcc_ld} -C link-arg=-fuse-ld=lld")
    flags += rustflags(target, without)
    flags.append(NO_PANIC_POSITIONS)
    flags.append(remap_paths(root, environ))
    env["RUSTFLAGS"] = " ".join(flag for flag in flags if flag)
    return env


def command_env(root: Path, target: str, environ: Mapping[str, str], without: str | None = None) -> dict[str, str]:
    """Cargo ignores `RUSTFLAGS` when `CARGO_ENCODED_RUSTFLAGS` is set."""
    env = {**environ, **build_env(root, target, environ, without)}
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    return env


def std_args(target: str = "", without: str | None = None) -> list[str]:
    """The standard library, and the level and the flags of each crate that differs from the profile."""
    steps = {step.name for step in steps_for(target) if step.name != without}
    levels: dict[str, int | str] = {**(dict.fromkeys(STD_LEVELS, "z") if "small-std" in steps else STD_LEVELS)}
    flags = dict.fromkeys(HOT_CRATES, MIR_FLAGS if "share-generics" in steps else HOT_FLAGS)
    profile = []
    if "marked-functions" in steps:
        levels |= dict.fromkeys(MARK_FLAGS, "z")
        flags |= {crate: (*flags.get(crate, ()), *marks) for crate, marks in MARK_FLAGS.items()}
    if "outlined-alloc" in steps:
        flags["alloc"] = ("-Zinline-mir=no",)
    if "inlined-mlua" in steps:
        flags["mlua"] = MIR_FLAGS
    if "no-cross-crate-copies" in steps:
        profile = [f"--config=profile.dist.rustflags={json.dumps([NO_CROSS_CRATE_COPIES])}", '--config=profile.dist.package."*".rustflags=[]']
    if "shared-generics-crate" in steps:
        levels[SHARED_CRATE], flags[SHARED_CRATE] = 0, SHARED_FLAGS
    return [
        *BUILD_STD,
        *(f"--config=profile.dist.package.{crate}.opt-level={json.dumps(level)}" for crate, level in levels.items()),
        "-Zprofile-rustflags",
        *profile,
        *(f"--config=profile.dist.package.{crate}.rustflags={json.dumps(given)}" for crate, given in flags.items()),
    ]


def cargo_command(
    target: str | None, features: str = "default", link_map: Path | None = None, without: str | None = None
) -> list[str]:
    """The dist build of the weavon program; without `target`, for the host into target/dist.

    `cargo rustc` gives the linker map flag to the link of the weavon program
    only, so cargo does not rebuild the other crates. `sign_arm64.sh` signs with
    the page size of Apple silicon, so the signature has a quarter of the hashes
    that the linker writes.
    """
    selected = ["--target", target] if target else []
    chosen = [] if features == "default" else ["--features", features]
    triple = target or host_triple() or ""
    build = [
        "--locked", *std_args(triple, without), *lto_args(triple, without), "--profile", "dist", *selected,
        "-p", "weavon-cli", "--bin", "weavon", *chosen,
    ]
    command = ["cargo", "build", *build]
    if link_map is not None:
        flag = f"-Wl,-map,{link_map}" if "-apple-" in triple else f"-Wl,-Map={link_map}"
        command = ["cargo", "rustc", *build, "--", "-C", f"link-arg={flag}"]
    if triple == "aarch64-apple-darwin":
        program = Path(target or "") / "dist" / "weavon"
        return ["bash", str(Path(__file__).with_name("sign_arm64.sh")), str(program), *command]
    return command


def load_alignments(program: bytes) -> list[int]:
    if program[:6] != b"\x7fELF\x02\x01":
        raise ValueError("not a 64-bit little-endian ELF program")
    table, = struct.unpack_from("<Q", program, 32)
    size, count = struct.unpack_from("<HH", program, 54)
    headers = [program[table + i * size:][:size] for i in range(count)]
    return [struct.unpack_from("<Q", header, 48)[0] for header in headers if struct.unpack_from("<I", header)[0] == 1]


def windows_imports(program: bytes) -> tuple[list[str], list[str]]:
    """The DLLs that a PE32+ program loads at its start, and the DLLs that it loads at their first call."""
    pe = struct.unpack_from("<I", program, 0x3C)[0]
    if program[pe:pe + 4] != b"PE\0\0" or program[pe + 24:pe + 26] != b"\x0b\x02":
        raise ValueError("not a 64-bit Windows program")
    count, options = struct.unpack_from("<H12xH", program, pe + 6)
    sections = [struct.unpack_from("<4I", program, pe + 24 + options + 40 * i + 8) for i in range(count)]

    def offset(rva: int) -> int:
        for _, start, size, raw in sections:
            if start <= rva < start + size:
                return rva - start + raw
        raise ValueError(f"no section holds the address {rva:#x}")

    def names(directory: int, entry: int, name_at: int) -> list[str]:
        table = struct.unpack_from("<I", program, pe + 24 + 112 + 8 * directory)[0]
        found = []
        while table and (name := struct.unpack_from("<I", program, offset(table) + name_at)[0]):
            start = offset(name)
            found.append(program[start:program.index(b"\0", start)].decode("ascii"))
            table += entry
        return found

    return names(1, 20, 12), names(13, 32, 4)


def import_faults(program: bytes) -> list[str]:
    try:
        at_start, delayed = windows_imports(program)
    except (ValueError, struct.error) as error:
        return [f"has no import tables that the check can read: {error}"]
    faults = []
    if runtime := [name for name in at_start + delayed if C_RUNTIME_DLL.match(name)]:
        faults.append(f"imports the C runtime, which must be static: {', '.join(runtime)}")
    if "ws2_32.dll" not in map(str.lower, delayed):
        loaded = next((name for name in at_start if name.lower() == "ws2_32.dll"), None)
        faults.append(f"loads {loaded} at each start" if loaded else "has no delayed import of ws2_32.dll")
    return faults


def stage_man(dist: Path) -> None:
    """Copy the manuals from the build script that supplied this executable."""
    origin = dist
    if not (origin / "weavon.d").is_file():
        host = host_triple()
        candidate = dist.parent / host / dist.name if host else None
        if candidate is not None and (candidate / "weavon.d").is_file():
            origin = candidate
    deps = (origin / "weavon.d").read_text(encoding="utf-8").splitlines()[0].replace("\\", "/")
    outputs = set(re.findall(r"/build/(weavon-cli-[a-f0-9]+)/out/commands\.rs(?: |$)", deps))
    if len(outputs) != 1:
        raise OSError("expected one CLI registry in weavon.d")
    source = origin / "build" / outputs.pop() / "out" / "man"
    if not (source / "weavon.1").is_file():
        raise OSError("missing weavon.1")
    target = dist / "man"
    target.mkdir(exist_ok=True)
    for obsolete in target.glob("weavon*.1"):
        if not (source / obsolete.name).is_file():
            obsolete.unlink()
    for page in source.glob("weavon*.1"):
        shutil.copyfile(page, target / page.name)


def build(target: str, features: str) -> int:
    env = command_env(ROOT, target, os.environ)
    code = subprocess.run(cargo_command(target, features), cwd=ROOT, env=env).returncode
    program = paths.cargo_target_dir(root=ROOT) / target / "dist" / "weavon"
    if code == 0 and target == host_triple() == "aarch64-apple-darwin":
        return subprocess.run([str(program), "selftest"]).returncode
    if code != 0 or not target.startswith("aarch64-unknown-linux-"):
        return code
    alignments = load_alignments(program.read_bytes())
    if min(alignments, default=0) < ARM64_LINUX_PAGE:
        print(f"error: the LOAD segments of {program} align to {alignments}, not to {ARM64_LINUX_PAGE}", file=sys.stderr)
        return 1
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    command = commands.add_parser("build", help="Build and sign the program into TARGET/dist of the build folder")
    command.add_argument("--target", required=True, help="Target triple of the build")
    command.add_argument("--features", choices=("default", "next"), default="default", help="Feature set of the build")
    flags = commands.add_parser("library-rustflags", help="Print RUSTFLAGS for the C and WebAssembly libraries")
    flags.add_argument("--target", required=True)
    stage = commands.add_parser("stage-man", help="Stage the generated manual pages beside the binary")
    stage.add_argument("dist", type=Path)
    args = parser.parse_args()
    if args.command == "library-rustflags":
        print(library_rustflags(args.target, os.environ))
        return 0
    try:
        if args.command == "stage-man":
            stage_man(args.dist)
            return 0
        return build(args.target, args.features)
    except OSError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
