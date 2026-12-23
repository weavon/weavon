#!/usr/bin/env python3
"""Proves that weavon converts with no child process and no network call.

On macOS each run is in `sandbox-exec`, which denies each fork, each exec of a
different program and each use of the network. It also kills the program, so an
attempt that the program would hide fails the run. It does not kill for an exec
of a file in the work folder, or for a local socket there. On Linux each run is under `strace -f`, and each such system call counts.

Before the first run, small programs do each forbidden act and two permitted
acts in the same sandbox. When a control gives a different result, the tool
proves nothing and stops with exit 2.

    python3 -B tools/offline/prove_offline.py [--weavon CMD] [--each-command]

--each-command also runs each job of `tools/verapdf/each_command.py`, but not
the servers. That tool reports a job that gives no PDF, so this tool only
counts it. CMD is a command line with one program. The default is WEAVON_BIN,
then the debug build. Exit 1 is a child process, a network call or a failed
conversion. Exit 77 is a missing sandbox-exec or strace.
"""

from __future__ import annotations

import argparse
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
CHILD, NETWORK, UNKNOWN = "child process", "network call", "kill of unknown cause"
SYSTEM_CALLS = "execve,execveat,?fork,?vfork,clone,?clone3,socket,connect"
SYSTEM_CALL = re.compile(r"^(?:\d+\s+)?(\w+)\((.*)", re.MULTILINE)
SERVERS = {"mcp", "preview", "server"}
CONTROLS = [
    ("a program that does nothing", ("/bin/bash", "-c", ":"), frozenset()),
    ("a hard link", ("/bin/ln", "made", "linked"), frozenset()),
    ("a fork", ("/bin/bash", "-c", "(:)"), frozenset({CHILD})),
    ("an exec", ("/bin/bash", "-c", "exec /usr/bin/true"), frozenset({CHILD})),
    ("a connection", ("/bin/bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/9"), frozenset({NETWORK})),
    ("a name lookup", ("/bin/bash", "-c", "exec 3<>/dev/tcp/example.invalid/80"), frozenset({NETWORK})),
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
    rules = ["(version 1)", "(allow default)", "(deny process-fork)", "(deny process-exec*)", "(deny network*)"]
    if CHILD in killed:
        rules += [f"(deny process-fork {kill})", f"(deny process-exec* {elsewhere} {kill})"]
    if NETWORK in killed:
        rules.append(f"(deny network* {elsewhere} {kill})")
    return "\n".join([*rules, f"(allow process-exec* (literal {quoted(program)}))"])


def run_in_sandbox(argv: list[str], cwd: Path) -> Outcome:
    program = Path(argv[0]).resolve()

    def run(*killed: str) -> subprocess.CompletedProcess:
        command = ["sandbox-exec", "-p", profile(program, cwd.resolve(), set(killed)), str(program), *argv[1:]]
        return subprocess.run(command, cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=SECONDS)

    proc = run(CHILD, NETWORK)
    acts = frozenset()
    if proc.returncode == KILLED:
        acts = frozenset(act for act in (CHILD, NETWORK) if run(act).returncode == KILLED) or frozenset({UNKNOWN})
    return Outcome(proc.returncode, proc.stdout, proc.stderr, acts)


def acts_in_trace(trace: str) -> frozenset[str]:
    # The first execve starts the program, and a clone with CLONE_THREAD is a
    # thread. The C library asks the local nscd socket for the name of the user,
    # so a connection to that socket is not a network call.
    acts = set()
    calls = SYSTEM_CALL.findall(trace)
    for name, arguments in calls[1:]:
        if name in ("socket", "connect"):
            if arguments.startswith("AF_INET") or (name == "connect" and "/nscd/socket" not in arguments):
                acts.add(NETWORK)
        elif "CLONE_THREAD" not in arguments:
            acts.add(CHILD)
    if not calls or calls[0][0] != "execve":
        raise RuntimeError(f"strace gave no trace: {trace[:200]!r}")
    return frozenset(acts)


def run_in_strace(argv: list[str], cwd: Path) -> Outcome:
    with tempfile.NamedTemporaryFile("r", encoding="utf-8", errors="replace") as log:
        command = ["strace", "-f", "-qq", "-o", log.name, "-e", f"trace={SYSTEM_CALLS}", *argv]
        proc = subprocess.run(command, cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=SECONDS)
        return Outcome(proc.returncode, proc.stdout, proc.stderr, acts_in_trace(log.read()))


TRACERS = {"darwin": ("sandbox-exec", run_in_sandbox), "linux": ("strace", run_in_strace)}


def tracer(platform: str = sys.platform):
    if platform not in TRACERS:
        raise ToolMissing(f"no tracer for {platform}")
    program, run = TRACERS[platform]
    if shutil.which(program) is None:
        raise ToolMissing(f"{program} is not on PATH")
    return run


def failed_controls(trace, cwd: Path) -> list[str]:
    failed = []
    (cwd / "made").touch()
    for name, command, expected in CONTROLS:
        outcome = trace(list(command), cwd)
        if outcome.acts != expected or (not expected and outcome.exit != 0):
            seen = ", ".join(sorted(outcome.acts)) or "no forbidden act"
            failed.append(f"{name} gave exit {outcome.exit} and {seen}: {outcome.stderr.strip()[-200:]}")
    return failed


class TracedBench(ec.Bench):
    def __init__(self, weavon: list[str], folder: Path, trace) -> None:
        super().__init__(weavon, folder)
        self.trace = trace
        self.lock = threading.Lock()
        self.runs = 0
        self.acts: Counter[str] = Counter()
        self.problems: list[str] = []

    def run(self, cwd: Path, *args: object) -> str:
        outcome = self.trace([*self.weavon, *map(str, args)], cwd)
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
        if failed := failed_controls(trace, folder):
            for line in failed:
                print(f"prove_offline: no proof, the control failed. {line}", file=sys.stderr)
            return EXIT_NO_PROOF
        print(f"controls: {len(CONTROLS)} of {len(CONTROLS)} give the expected result")
        bench = TracedBench(weavon, folder, trace)
        passed = prove_core(bench)
        if args.each_command:
            passed += prove_each_command(bench)
        for name, count in passed.items():
            print(f"{name}: {count}")
        acts = f"{bench.acts[CHILD]} child processes, {bench.acts[NETWORK]} network calls"
        print(f"{bench.runs} runs: {acts}, {len(bench.problems)} failures")
        for problem in bench.problems:
            print(f"prove_offline: {problem}", file=sys.stderr)
    return 1 if bench.problems else 0


if __name__ == "__main__":
    sys.exit(main())
