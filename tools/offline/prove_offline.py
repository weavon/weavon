#!/usr/bin/env python3
"""Proves that weavon converts with no child process, no network call and no write outside the output folder.

Each conversion runs in its own output folder. HOME and TMPDIR name two empty
folders outside it, so a hidden cache or temporary file is a write outside. By
default weavon keeps its index of the system fonts in the cache folder of the
user. WEAVON_FONT_CACHE puts that index in the output folder for these runs. A
run that only lists formats or options has no output folder.

On macOS each run is in `sandbox-exec`, which denies each fork, each exec of a
different program, each use of the network and each write outside the output
folder. It also kills the program, so an attempt that the program would hide
fails the run. It does not kill for an exec of a file in the output folder, or for
a local socket there. On Linux each run is under `strace -f`, and each such
system call counts, also when it fails.

Before the first run, small programs do each forbidden act and some permitted
acts in the same sandbox. When a control gives a different result, the tool
proves nothing and stops with exit 2.

    python3 -B tools/offline/prove_offline.py [--weavon CMD] [--each-command]

--each-command also runs each job of `tools/verapdf/each_command.py`, but not
the servers. That tool reports a job that gives no PDF, so this tool only
counts it. CMD is a command line with one program. The default is WEAVON_BIN,
then the debug build. Exit 1 is a forbidden act or a failed conversion. Exit 77
is a missing weavon, sandbox-exec or strace.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "tools"), str(ROOT / "tools/verapdf")]
import each_command as ec  # noqa: E402
import paths  # noqa: E402
from tool_missing import EXIT_TOOL_MISSING, ToolMissing  # noqa: E402

EXIT_NO_PROOF = 2
SECONDS = 180
KILLED = -9
CHILD, NETWORK, WRITE, UNKNOWN = "child process", "network call", "write outside the output folder", "kill of unknown cause"
DEVICES = ("/dev/null", "/dev/tty", "/dev/dtracehelper")
# The Linux system calls that change a file by its name, and which of their strings name it.
WRITE_CALLS = {
    **dict.fromkeys(("open", "openat", "openat2", "creat", "truncate", "mkdir", "mkdirat", "mknod", "mknodat", "rmdir"), slice(1)),
    **dict.fromkeys(("unlink", "unlinkat", "chmod", "fchmodat", "fchmodat2", "chown", "lchown", "fchownat"), slice(1)),
    **dict.fromkeys(("utime", "utimes", "futimesat", "utimensat", "setxattr", "lsetxattr", "removexattr", "lremovexattr"), slice(1)),
    **dict.fromkeys(("rename", "renameat", "renameat2"), slice(2)),
    **dict.fromkeys(("link", "linkat", "symlink", "symlinkat"), slice(1, 2)),
}
SYSTEM_CALLS = ",".join(["execve,execveat,?fork,?vfork,clone,?clone3,socket,connect", *(f"?{name}" for name in WRITE_CALLS)])
SYSTEM_CALL = re.compile(r"(\w+)\((.*)")
NAMED_FILE = re.compile(r'(?:(?:AT_FDCWD|\d+)(?:<([^>]*)>)?, )?"((?:[^"\\]|\\.)*)"')
OPENED_TO_WRITE = re.compile(r"\bO_(?:WRONLY|RDWR|CREAT|TRUNC)\b")
OPENED_FILE = re.compile(r"= \d+<(/[^>]*)>$")
SERVERS = {"mcp", "preview", "server"}
CONTROLS = [
    ("a program that does nothing", ("/bin/bash", "-c", ":"), frozenset()),
    ("a hard link", ("/bin/ln", "made", "linked"), frozenset()),
    ("a write in the output folder", ("/bin/bash", "-c", ": > written"), frozenset()),
    ("a fork", ("/bin/bash", "-c", "(:)"), frozenset({CHILD})),
    ("an exec", ("/bin/bash", "-c", "exec /usr/bin/true"), frozenset({CHILD})),
    ("a connection", ("/bin/bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/9"), frozenset({NETWORK})),
    ("a name lookup", ("/bin/bash", "-c", "exec 3<>/dev/tcp/example.invalid/80"), frozenset({NETWORK})),
    ("a write to HOME", ("/bin/bash", "-c", ': > "$HOME/planted"'), frozenset({WRITE})),
    ("a write to TMPDIR", ("/bin/bash", "-c", ': > "$TMPDIR/planted"'), frozenset({WRITE})),
    ("a write next to the output folder", ("/bin/bash", "-c", ": > ../planted"), frozenset({WRITE})),
]


@dataclass(frozen=True)
class Outcome:
    exit: int
    stdout: str
    stderr: str
    acts: frozenset[str]


def quoted(path: Path) -> str:
    return '"' + str(path).replace("\\", "\\\\").replace('"', '\\"') + '"'


def profile(program: Path, folder: Path, killed: set[str]) -> str:
    # macOS checks each path rule on the two names of a new hard link. So a kill
    # rule must not match a path in `folder`, or it kills a program that saves
    # its output with a hard link. The plain denials have no such exception.
    elsewhere = f"(require-not (subpath {quoted(folder)}))"
    kill = "(with send-signal SIGKILL)"
    writable = " ".join([f"(subpath {quoted(folder)})", *(f'(literal "{device}")' for device in DEVICES)])
    rules = ["(version 1)", "(allow default)", "(deny process-fork)", "(deny process-exec*)", "(deny network*)"]
    if CHILD in killed:
        rules += [f"(deny process-fork {kill})", f"(deny process-exec* {elsewhere} {kill})"]
    if NETWORK in killed:
        rules.append(f"(deny network* {elsewhere} {kill})")
    rules.append(f"(deny file-write* {elsewhere} {kill})" if WRITE in killed else "(deny file-write*)")
    return "\n".join([*rules, f"(allow file-write* {writable})", f"(allow process-exec* (literal {quoted(program)}))"])


def run_in_sandbox(argv: list[str], cwd: Path, writable: Path, env: dict[str, str]) -> Outcome:
    program = Path(argv[0]).resolve()

    def run(*killed: str) -> subprocess.CompletedProcess:
        command = ["sandbox-exec", "-p", profile(program, writable, set(killed)), str(program), *argv[1:]]
        return subprocess.run(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=SECONDS)

    forbidden = (CHILD, NETWORK, WRITE)
    proc = run(*forbidden)
    acts = frozenset()
    if proc.returncode == KILLED:
        acts = frozenset(act for act in forbidden if run(act).returncode == KILLED) or frozenset({UNKNOWN})
    return Outcome(proc.returncode, proc.stdout, proc.stderr, acts)


def system_calls(trace: str) -> list[tuple[str, str]]:
    """strace cuts a call in two lines when a different thread runs before its end."""
    calls, started = [], {}
    for line in trace.splitlines():
        thread, _, text = line.partition(" ") if line[:1].isdigit() else ("", "", line)
        text = text.strip()
        if text.endswith("<unfinished ...>"):
            started[thread] = text.removesuffix("<unfinished ...>")
            continue
        if text.startswith("<... "):
            text = started.pop(thread, "") + text.partition(" resumed>")[2]
        calls.append(text)
    return [call.groups() for text in [*calls, *started.values()] if (call := SYSTEM_CALL.match(text))]


def writes_outside(name: str, arguments: str, cwd: Path, writable: Path) -> bool:
    if name.startswith("open") and not OPENED_TO_WRITE.search(arguments):
        return False
    files = [os.path.join(cwd, folder, file) for folder, file in NAMED_FILE.findall(arguments)[WRITE_CALLS[name]]]
    files = [os.path.join(os.path.realpath(os.path.dirname(file)), os.path.basename(file)) for file in files]
    files += OPENED_FILE.findall(arguments)
    return any(file not in DEVICES and not Path(os.path.normpath(file)).is_relative_to(writable) for file in files)


def acts_in_trace(trace: str, cwd: Path, writable: Path) -> frozenset[str]:
    # The first execve starts the program, and a clone with CLONE_THREAD is a
    # thread. The C library asks the local nscd socket for the name of the user,
    # so a connection to that socket is not a network call.
    acts = set()
    calls = system_calls(trace)
    for name, arguments in calls[1:]:
        if name in ("socket", "connect"):
            if arguments.startswith("AF_INET") or (name == "connect" and "/nscd/socket" not in arguments):
                acts.add(NETWORK)
        elif name in WRITE_CALLS:
            if writes_outside(name, arguments, cwd, writable):
                acts.add(WRITE)
        elif "CLONE_THREAD" not in arguments:
            acts.add(CHILD)
    if not calls or calls[0][0] != "execve":
        raise RuntimeError(f"strace gave no trace: {trace[:200]!r}")
    return frozenset(acts)


def run_in_strace(argv: list[str], cwd: Path, writable: Path, env: dict[str, str]) -> Outcome:
    with tempfile.NamedTemporaryFile("r", encoding="utf-8", errors="replace") as log:
        command = ["strace", "-f", "-y", "-qq", "-o", log.name, "-e", f"trace={SYSTEM_CALLS}", *argv]
        proc = subprocess.run(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=SECONDS)
        return Outcome(proc.returncode, proc.stdout, proc.stderr, acts_in_trace(log.read(), cwd, writable))


TRACERS = {"darwin": ("sandbox-exec", run_in_sandbox), "linux": ("strace", run_in_strace)}


def tracer(platform: str = sys.platform):
    if platform not in TRACERS:
        raise ToolMissing(f"no tracer for {platform}")
    program, run = TRACERS[platform]
    if shutil.which(program) is None:
        raise ToolMissing(f"{program} is not on PATH")
    return run


def outside_env(folder: Path) -> dict[str, str]:
    places = {name: folder / name.lower() for name in ("HOME", "TMPDIR")}
    for place in places.values():
        place.mkdir()
    kept = {name: value for name, value in os.environ.items() if not name.startswith(("XDG_", "WEAVON_"))}
    return {**kept, **{name: str(place) for name, place in places.items()}, "WEAVON_FONT_CACHE": "font-index.bin"}


def failed_controls(trace, cwd: Path, env: dict[str, str]) -> list[str]:
    failed = []
    cwd.mkdir()
    (cwd / "made").touch()
    for name, command, expected in CONTROLS:
        outcome = trace(list(command), cwd, cwd, env)
        if outcome.acts != expected or (not expected and outcome.exit != 0):
            seen = ", ".join(sorted(outcome.acts)) or "no forbidden act"
            failed.append(f"{name} gave exit {outcome.exit} and {seen}: {outcome.stderr.strip()[-200:]}")
    return failed


class TracedBench(ec.Bench):
    def __init__(self, weavon: list[str], folder: Path, trace, env: dict[str, str]) -> None:
        super().__init__(weavon, folder)
        folder.mkdir()
        self.trace = trace
        self.env = env
        self.lock = threading.Lock()
        self.runs = 0
        self.acts: Counter[str] = Counter()
        self.problems: list[str] = []

    def run(self, cwd: Path, *args: object) -> str:
        writable = cwd if cwd.is_relative_to(self.folder) else self.folder / "no-output"
        outcome = self.trace([*self.weavon, *map(str, args)], cwd, writable, self.env)
        with self.lock:
            self.runs += 1
            self.acts.update(outcome.acts)
            self.problems += [f"weavon {' '.join(map(str, args))}: {act}" for act in sorted(outcome.acts)]
        if outcome.exit == ec.REFUSED_INPUT:
            raise ec.RefusedInput
        if outcome.exit:
            raise RuntimeError(f"exit {outcome.exit}: {outcome.stderr.strip()[-300:]}")
        return outcome.stdout


@dataclass(frozen=True)
class Step:
    name: str
    args: tuple[str, ...]
    output: str | None = None


def core_steps(document: Path, other: Path) -> list[Step]:
    source, resources = str(document), ec.CONVERT[1]
    written = ("html", "pdf", "docx", "epub", "pptx", "tex")
    return [
        *(Step(f"Markdown to {name}", (source, resources, "-s", "-o", f"out.{name}"), f"out.{name}") for name in written),
        Step("Markdown to PDF, no option", (source, resources, "-o", "plain.pdf"), "plain.pdf"),
        Step("DOCX to PDF", ("out.docx", "-o", "docx.pdf"), "docx.pdf"),
        Step("DOCX to Markdown", ("out.docx", "-o", "docx.md"), "docx.md"),
        Step("EPUB to PDF", ("out.epub", "-o", "epub.pdf"), "epub.pdf"),
        Step("PPTX to PDF", ("out.pptx", "-o", "pptx.pdf"), "pptx.pdf"),
        Step("HTML to PDF", ("out.html", resources, "-o", "html.pdf"), "html.pdf"),
        Step("LaTeX to PDF", ("out.tex", resources, "-o", "latex.pdf"), "latex.pdf"),
        Step("PDF to Markdown", ("out.pdf", "-o", "pdf.md"), "pdf.md"),
        Step("diff to PDF", ("diff", source, str(other), "-o", "redline.pdf"), "redline.pdf"),
        Step("pdf merge", ("pdf", "merge", "out.pdf", "docx.pdf", "-o", "merged.pdf"), "merged.pdf"),
        Step("pdf redact", ("pdf", "redact", "out.pdf", "--rect", "1:72,600,300,740", "-o", "redacted.pdf"), "redacted.pdf"),
        Step("redact", ("redact", "out.pdf", "--profile", "pii", "-o", "pii.pdf"), "pii.pdf"),
        Step("check a PDF", ("check", "out.pdf", "--json")),
        Step("check Markdown", ("check", source, "--json")),
        Step("extract", ("extract", "out.pdf", "--format", "json")),
    ]


def prove_core(bench: TracedBench) -> Counter[str]:
    def prove(numbered: tuple[int, Path]) -> Counter[str]:
        number, document = numbered
        folder = bench.folder / f"core-{number}"
        folder.mkdir()
        passed: Counter[str] = Counter()
        for step in core_steps(document, ec.DOCUMENTS[number - 1]):
            try:
                text = bench.run(folder, *step.args)
                size = (folder / step.output).stat().st_size if step.output else len(text)
                if size == 0:
                    raise RuntimeError("the output is empty")
                passed[step.name] += 1
            except (RuntimeError, OSError, ec.RefusedInput, subprocess.TimeoutExpired) as error:
                with bench.lock:
                    bench.problems.append(f"{step.name}, {document.name}: {error!r}")
        return passed

    with ThreadPoolExecutor(ec.WORKERS) as pool:
        return sum(pool.map(prove, enumerate(ec.DOCUMENTS)), Counter())


def prove_each_command(bench: TracedBench) -> Counter[str]:
    jobs = [job for name, make in ec.WRITES.items() if name not in SERVERS for job in make(bench)]
    passed: Counter[str] = Counter()
    for job, path, _ in ec.write_pdfs(jobs, bench.folder / "jobs"):
        passed["no PDF" if path is None else job.command] += 1
    return passed


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--weavon", help="weavon command (default: $WEAVON_BIN, then the debug build)")
    parser.add_argument("--each-command", action="store_true", help="also run each job of tools/verapdf/each_command.py")
    args = parser.parse_args(argv)
    try:
        weavon = ec.corpus.tool_command(args.weavon, "WEAVON_BIN", str(paths.cargo_binary("weavon", "debug")))
        trace = tracer()
    except ToolMissing as error:
        print(f"prove_offline: {error}", file=sys.stderr)
        return EXIT_TOOL_MISSING
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp).resolve()
        env = outside_env(folder)
        if failed := failed_controls(trace, folder / "controls", env):
            for line in failed:
                print(f"prove_offline: no proof, the control failed. {line}", file=sys.stderr)
            return EXIT_NO_PROOF
        print(f"controls: {len(CONTROLS)} of {len(CONTROLS)} give the expected result")
        bench = TracedBench(weavon, folder / "work", trace, env)
        passed = prove_core(bench)
        if args.each_command:
            passed += prove_each_command(bench)
        for name, count in passed.items():
            print(f"{name}: {count}")
        acts = f"{bench.acts[CHILD]} child processes, {bench.acts[NETWORK]} network calls, {bench.acts[WRITE]} writes outside the output folder"
        print(f"{bench.runs} runs: {acts}, {len(bench.problems)} failures")
        for problem in bench.problems:
            print(f"prove_offline: {problem}", file=sys.stderr)
    return 1 if bench.problems else 0


if __name__ == "__main__":
    sys.exit(main())
