#!/usr/bin/env python3
"""Measures how LLVM flags change the size of a program, from its bitcode and with no new build.

    bitcode_replay.py capture DIR --target T [--features next] [--llvm-arg=FLAG]...
    bitcode_replay.py capture DIR --target T --source FILE.rs [--opt-level L]
        [--llvm-arg=FLAG]...
    bitcode_replay.py capture DIR --target T --object FILE.o [--merged FILE.bc]
        [--optimized FILE.bc] [--opt-level L] [--llvm-arg=FLAG]...
    bitcode_replay.py replay DIR [--try="FLAG..."]... [--optimized]
        [--symbol NAME] [--jobs N] [--json]

capture saves one fat LTO build in DIR: the merged bitcode of all crates before
the optimizer, the bitcode after it, and the object file of rustc. The build is
the dist recipe of the weavon program, one Rust file, or your own files. It does
not link, so it needs no linker and no system libraries of the target. The dist
recipe needs `rust-src` and a C compiler for the target, and --source needs the
Rust standard library of the target.

replay runs `opt` and `llc` on the merged bitcode, first with the flags of the
build. When a section of that object differs from the object of rustc, the tool
gives no numbers and stops with exit 2. Then it runs each --try with its flags
added and prints each kind of section that has a different size. --optimized starts from the
optimized bitcode and runs only `llc`. That is faster, and it is correct only for
flags of the code generator. --symbol also prints the changed instructions of one
function. Exit 1 is a --try that LLVM refuses or that stops LLVM. Exit 2 is each
other error.

The sizes are those of the object file. The linker removes unused and identical
sections later. A flag in RUSTFLAGS also changes the build of each crate before
the merge, and --llvm-arg and --try do not. So prove a flag with a dist build
before you use it.

A bitcode file of your own needs `-Cllvm-args=-preserve-bc-uselistorder`. LLVM
makes different code when the order of the uses is lost.
"""

from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dist_build  # noqa: E402

MERGED, OPTIMIZED, DIRECT, RECORD = "merged.bc", "optimized.bc", "rustc.o", "capture.json"
EXIT_NO_PROOF = 2
KEEP_USES = "-preserve-bc-uselistorder"
PIC = "-relocation-model=pic"
# rustc optimizes for size at level 2, with the size attributes of each function.
SIZE_PASSES = ("-passes=lto<O2>", "-vectorize-loops=false", "-vectorize-slp=false", "-interleave-loops=false", "-disable-loop-unrolling")
OPT_LEVELS = {"z": SIZE_PASSES, "s": SIZE_PASSES, "2": ("-passes=lto<O2>", "-vectorize-slp=false"), "3": ("-passes=lto<O3>",)}
OPT_FLAGS = (PIC, "-enable-merge-functions", "-preserve-alignment-assumptions-during-inlining=false", KEEP_USES)
LLC_FLAGS = ("-filetype=obj", PIC, "-function-sections", "-data-sections", "-trap-unreachable", "-generate-arange-section")
LINKER = """#!/bin/sh
while [ $# -gt 0 ]; do
    case "$1" in
        -o) : > "$2"; shift ;;
        /OUT:*) : > "${1#/OUT:}" ;;
    esac
    shift
done
"""
UNSTABLE = {**os.environ, "RUSTC_BOOTSTRAP": "1"}
SECTION = re.compile(r"^  Section \{\n(.*?)^  \}", re.MULTILINE | re.DOTALL)
FIELD = re.compile(r"^    (\w+): (\S*)", re.MULTILINE)
LOCAL_NUMBER = re.compile(r"\.\d+(?=\.rel$|$)")
GROUP = re.compile(r"\.(?:data\.rel\.ro|[a-z_]+)")


class ReplayError(Exception):
    pass


class LlvmFailure(Exception):
    pass


@dataclass(frozen=True)
class Capture:
    target: str
    opt_level: str
    cpu: str
    llvm_args: tuple[str, ...]
    llvm: str


@dataclass(frozen=True)
class Section:
    name: str
    size: int
    digest: str


def llvm_tool(name: str) -> str:
    path = dist_build.bundled_linkers(dist_build.host_triple() or "").parent / name
    if not path.is_file():
        raise ReplayError(f"{path} is missing (rustup component add llvm-tools)")
    return str(path)


def llvm_version() -> str:
    return re.search(r"LLVM version: (\S+)", subprocess.check_output(["rustc", "-vV"], text=True))[1]


def rustc_settings(command: list[str]) -> dict[str, list[str]]:
    options = [word.removeprefix("-C") or following for word, following in zip(command, [*command[1:], ""]) if word.startswith("-C")]
    settings = defaultdict(list)
    for name, _, value in (option.partition("=") for option in options):
        settings[name].append(value)
    return settings


def default_cpu(target: str) -> str:
    command = ["rustc", "-Zunstable-options", "--print=target-spec-json", "--target", target]
    return json.loads(subprocess.check_output(command, env=UNSTABLE, text=True)).get("cpu", "generic")


def only_file(folder: Path, pattern: str) -> Path:
    found = sorted(folder.rglob(pattern))
    if len(found) != 1:
        raise ReplayError(f"the build wrote {len(found)} files {pattern}, not 1. The program needs fat LTO.")
    return found[0]


def save_build(args: argparse.Namespace) -> dict[str, list[str]]:
    """Returns the `-C` options of rustc for the program."""
    out, target, source = args.folder, args.target, args.source
    with tempfile.TemporaryDirectory(dir=out) as temp:
        folder = Path(temp).resolve()
        linker = folder / "linker"
        linker.write_text(LINKER)
        linker.chmod(0o755)
        emit = [
            "-Csave-temps", f"-Ztemps-dir={folder}", "-Cstrip=none", f"-Clinker={linker}",
            *(f"-Cllvm-args={flag}" for flag in (KEEP_USES, *args.llvm_arg)),
            f"--emit=llvm-bc={folder / OPTIMIZED}", f"--emit=obj={folder / DIRECT}",
        ]
        if source:
            env = UNSTABLE
            command = [
                "rustc", "--target", target, "--edition=2024", "--crate-name=replay", "-Clto=fat", "-Ccodegen-units=1", "-Cpanic=abort",
                f"-Copt-level={args.opt_level}", *emit, "--emit=link", "--out-dir", str(folder), str(source),
            ]
            rustc = command
        else:
            env = dist_build.command_env(dist_build.ROOT, target, os.environ)
            env["CARGO_TARGET_DIR"] = str(dist_build.paths.cargo_target_dir(root=dist_build.ROOT) / "bitcode-replay")
            recipe = dist_build.cargo_command(target, args.features)
            command = ["cargo", "rustc", "-v", *recipe[recipe.index("cargo") + 2:], "--", *emit]
        done = subprocess.run(command, cwd=None if source else dist_build.ROOT, env=env, stderr=subprocess.PIPE, text=True)
        if done.returncode:
            raise ReplayError(f"{command[0]} failed with exit {done.returncode}\n{done.stderr[-3000:]}")
        if not source:
            rustc = next(shlex.split(line) for line in done.stderr.splitlines() if str(folder / OPTIMIZED) in line and "Running" in line)
        shutil.move(only_file(folder, "*.lto.after-restriction.bc"), out / MERGED)
        shutil.move(folder / OPTIMIZED, out / OPTIMIZED)
        shutil.move(folder / DIRECT, out / DIRECT)
        return rustc_settings(rustc)


def capture(args: argparse.Namespace) -> int:
    given = {MERGED: args.merged, OPTIMIZED: args.optimized, DIRECT: args.object}
    if any(given.values()) and not (args.object and (args.merged or args.optimized)):
        raise ReplayError("your own build needs --object, and --merged or --optimized")
    args.folder.mkdir(parents=True, exist_ok=True)
    for name in (*given, RECORD):
        (args.folder / name).unlink(missing_ok=True)
    if args.object:
        for name, file in given.items():
            if file:
                shutil.copyfile(file, args.folder / name)
        settings = {"opt-level": [args.opt_level], "llvm-args": args.llvm_arg}
    else:
        settings = save_build(args)
    level = settings["opt-level"][-1]
    cpu = settings.get("target-cpu", [default_cpu(args.target)])[-1]
    flags = tuple(flag for value in settings["llvm-args"] for flag in value.split() if flag != KEEP_USES)
    if level not in OPT_LEVELS:
        raise ReplayError(f"the build has opt-level {level}, and the tool knows {', '.join(OPT_LEVELS)}")
    record = Capture(args.target, level, cpu, flags, llvm_version())
    (args.folder / RECORD).write_text(json.dumps(asdict(record), indent=2) + "\n", encoding="utf-8")
    print(f"{args.folder}: {args.target}, opt-level {level}, LLVM flags: {' '.join(flags) or 'none'}")
    return 0


def llvm(tool: str, *args: str | Path) -> str:
    done = subprocess.run([llvm_tool(tool), *map(str, args)], stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace")
    if done.returncode:
        said = [line for line in done.stderr.splitlines() if re.search(r"error:|^LLVM ERROR|^\d+\.\s+Running|Unknown command|Did you mean", line)]
        detail = "\n".join(said or done.stderr.splitlines()[-5:])
        raise LlvmFailure(f"{tool} exit {done.returncode}\n{detail}")
    return done.stdout


def replay_object(folder: Path, record: Capture, flags: list[str], from_optimized: bool, out: Path) -> Path:
    added = [*record.llvm_args, *flags]
    bitcode = folder / OPTIMIZED
    if not from_optimized:
        bitcode = out.with_suffix(".bc")
        llvm("opt", *OPT_LEVELS[record.opt_level], *OPT_FLAGS, *added, folder / MERGED, "-o", bitcode)
    level = "-O3" if record.opt_level == "3" else "-O2"
    # Only the Windows objects of rustc have a trap after a call that does not return.
    traps = [] if "-windows-" in record.target else ["-no-trap-after-noreturn"]
    # A function that LLVM itself makes has no CPU attribute, so llc needs the CPU of the build.
    llvm("llc", level, f"-mcpu={record.cpu}", *LLC_FLAGS, *traps, *added, bitcode, "-o", out)
    return out


def sections(path: Path) -> list[Section]:
    """The sections that the linker can put in the program."""
    data = path.read_bytes()
    found = []
    for text in SECTION.findall(llvm("llvm-readobj", "--sections", path)):
        field = dict(FIELD.findall(text))
        # LLVM numbers the local names in the order that it makes them, and the program does not keep the names.
        name = LOCAL_NUMBER.sub("", field["Name"])
        if "Segment" in field:
            name = f"{field['Segment']},{name}"
        size = int(field.get("RawDataSize") or field["Size"], 0)
        elf, coff = "Flags" in text, "RawDataSize" in field
        if not size or name.startswith((".debug", ".llvm", ".drectve", "__DWARF", "__LLVM")) or (elf and "SHF_ALLOC" not in text):
            continue
        zeros = re.search("SHT_NOBITS|zerofill|UNINITIALIZED_DATA", text, re.IGNORECASE)
        at = int(field["PointerToRawData" if coff else "Offset"], 0)
        content = b"" if zeros else data[at:at + size]
        found.append(Section(name, size, hashlib.sha256(content).hexdigest()))
    if not found:
        raise ReplayError(f"{path} has no section of a program")
    return found


def totals(found: list[Section]) -> Counter[str]:
    groups: Counter[str] = Counter()
    for section in found:
        group = GROUP.match(section.name)
        groups[group[0] if group else section.name] += section.size
    return groups


def differences(expected: list[Section], actual: list[Section]) -> list[str]:
    left, right = Counter(expected), Counter(actual)
    return [
        f"{who} only: {section.name}, {section.size:,} B"
        for who, only in (("rustc", left - right), ("replay", right - left))
        for section in only
    ]


def instructions(path: Path, symbol: str) -> list[str]:
    text = llvm("llvm-objdump", "-d", "--no-leading-addr", "--no-show-raw-insn", f"--disassemble-symbols={symbol}", path)
    _, found, code = text.partition(f"<{symbol}>:\n")
    if not found:
        raise ReplayError(f"the program has no function {symbol}")
    return code.splitlines()


def calibrate(folder: Path, record: Capture, from_optimized: bool, work: Path) -> Path:
    if (installed := llvm_version()) != record.llvm:
        raise ReplayError(f"no calibration. LLVM {record.llvm} made the capture and LLVM {installed} is installed")
    for name in (OPTIMIZED if from_optimized else MERGED, DIRECT):
        if not (folder / name).is_file():
            raise ReplayError(f"no calibration. {folder / name} is missing")
    base = replay_object(folder, record, [], from_optimized, work / "base.o")
    direct = sections(folder / DIRECT)
    if wrong := differences(direct, sections(base)):
        raise ReplayError("\n  ".join([f"no calibration. {len(wrong)} sections differ from the object of rustc", *wrong[:10]]))
    print(f"calibration: {len(direct):,} sections are equal to the object of rustc", file=sys.stderr)
    return base


def replay(args: argparse.Namespace) -> int:
    record = json.loads((args.folder / RECORD).read_text(encoding="utf-8"))
    record = Capture(**{**record, "llvm_args": tuple(record["llvm_args"])})
    with tempfile.TemporaryDirectory(dir=args.folder) as temp:
        work = Path(temp)
        base = calibrate(args.folder, record, args.optimized, work)
        before = totals(sections(base))
        original = instructions(base, args.symbol) if args.symbol else []

        def attempt(numbered: tuple[int, str]) -> dict:
            number, flags = numbered
            try:
                made = replay_object(args.folder, record, shlex.split(flags), args.optimized, work / f"try-{number}.o")
            except LlvmFailure as error:
                return {"flags": flags, "error": str(error)}
            after = totals(sections(made))
            result = {"flags": flags, "sections": {name: {"before": before[name], "after": after[name]} for name in sorted(before | after)}}
            if args.symbol:
                result["instructions"] = list(difflib.unified_diff(original, instructions(made, args.symbol), "before", "after", lineterm=""))
            return result

        with ThreadPoolExecutor(args.jobs) as pool:
            results = list(pool.map(attempt, enumerate(args.tries)))
    if args.json:
        print(json.dumps({"target": record.target, "base": dict(before), "tries": results}, indent=2))
    else:
        print_report(before, results)
    return 1 if any("error" in result for result in results) else 0


def print_report(before: Counter[str], results: list[dict]) -> None:
    print("base\n" + "\n".join(f"  {name:<28}{size:>12,} B" for name, size in sorted(before.items())))
    for result in results:
        print(f"\n{result['flags']}")
        if "error" in result:
            print("  FAILED " + result["error"].replace("\n", "\n    "))
            continue
        changed = {name: sizes for name, sizes in result["sections"].items() if sizes["before"] != sizes["after"]}
        for name, sizes in changed.items():
            print(f"  {name:<28}{sizes['before']:>12,} -> {sizes['after']:>12,} B  {sizes['after'] - sizes['before']:>+11,}")
        total = sum(sizes["after"] - sizes["before"] for sizes in changed.values())
        print(f"  {'all sections':<28}{total:>+42,}" if changed else "  no section has a different size")
        for line in result.get("instructions", []):
            print(f"    {line}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)
    command = commands.add_parser("capture", help="Save the bitcode and the object file of one build")
    command.set_defaults(run=capture)
    command.add_argument("folder", type=Path, metavar="DIR")
    command.add_argument("--target", required=True, help="Target triple of the build")
    command.add_argument("--features", choices=("default", "next"), default="default", help="Feature set of the weavon program")
    command.add_argument("--source", type=Path, help="A Rust file with a main function, in place of the weavon program")
    command.add_argument("--opt-level", choices=OPT_LEVELS, default="z", help="Level of --source or of your own files")
    command.add_argument("--object", type=Path, help="Your own object file of rustc")
    command.add_argument("--merged", type=Path, help="Your own *.lto.after-restriction.bc of -Csave-temps")
    command.add_argument("--optimized", type=Path, help="Your own file of --emit=llvm-bc")
    command.add_argument("--llvm-arg", action="append", default=[], metavar="FLAG", help="An LLVM flag to add to the build, or a flag that your own files have, as --llvm-arg=-FLAG")
    command = commands.add_parser("replay", help="Compare LLVM flags on a saved build")
    command.set_defaults(run=replay)
    command.add_argument("folder", type=Path, metavar="DIR")
    command.add_argument("--try", action="append", default=[], dest="tries", metavar="FLAGS", help='LLVM flags to add, as --try="-FLAG -FLAG"')
    command.add_argument("--optimized", action="store_true", help="Run only the code generator")
    command.add_argument("--symbol", help="Also print the changed instructions of this function")
    command.add_argument("--jobs", type=int, default=1, help="Number of --try runs at the same time")
    command.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        return args.run(args)
    except (ReplayError, LlvmFailure, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return EXIT_NO_PROOF


if __name__ == "__main__":
    sys.exit(main())
