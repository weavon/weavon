"""Part `native` checks that the native commands give the same result on both debug programs."""

import collections
import concurrent.futures
import dataclasses
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import native_cases
from part_bytes import OFFLINE_ENV, SOURCE_DATE_EPOCH, TIMEOUT_SECONDS, block_network, first_change, refuse_network
from part_conformance import build_programs
from sides import REPO, KitError, run_limited, tail

NAME = "native"
SHIELD_CORPUS = REPO / "tools" / "evals" / "shield" / "generate.py"
EXCERPT_BYTES = 24
VOLATILE = (
    (re.compile(rb'"id": "[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}"'), b'"id": "RANDOM"'),
    (re.compile(rb"WEAVON_UNTRUSTED_DOCUMENT_[0-9a-f]{16}"), b"WEAVON_UNTRUSTED_DOCUMENT_RANDOM"),
    (re.compile(rb'"elapsed_ms": [0-9]+'), b'"elapsed_ms": TIME'),
    (re.compile(rb"\) in [0-9.]+ m?s\n"), b") in TIME\n"),
)


@dataclasses.dataclass(frozen=True)
class Result:
    exit: int
    stdout: bytes
    stderr: bytes

    @property
    def worked(self):
        """Exit code 1 is a finding of `check` or `diff`, or an input and output error, which has a message."""
        return self.exit == 0 or self.exit == 1 and b"error: " not in self.stderr


@dataclasses.dataclass(frozen=True)
class Outcome:
    results: tuple[Result, ...]
    files: dict[str, bytes | None]


def place(case, folder):
    work = folder / "work"
    work.mkdir(parents=True)
    for name, source in case.files.items():
        path = work / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(source.encode() if isinstance(source, str) else source.read_bytes())
        os.utime(path, (int(SOURCE_DATE_EPOCH),) * 2)
    return work


def stable(data):
    for pattern, word in VOLATILE:
        data = pattern.sub(word, data)
    return data


def left_files(work):
    return {str(path.relative_to(work)): stable(path.read_bytes()) if path.is_file() else None for path in sorted(work.rglob("*"))}


def run_case(program, case, folder):
    work = place(case, folder)
    try:
        block = block_network(folder)
        for name, script in case.scripts_on_path.items():
            (folder / "bin" / name).write_text(script, encoding="utf-8")
            (folder / "bin" / name).chmod(0o755)
        (folder / "bin" / "weavon").symlink_to(program)
        (folder / "tmp").mkdir()
        env = {**OFFLINE_ENV, **block.env, "TMPDIR": str(folder / "tmp"), **case.env}
        results = []
        for step in case.steps:
            done = run_limited([str(folder / "bin" / "weavon"), *step], f"native: {case.name}: {' '.join(step)}: {program}", TIMEOUT_SECONDS,
                               cwd=work, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            refuse_network(block, f"native: {case.name}", program)
            results.append(Result(done.returncode, stable(done.stdout), stable(done.stderr)))
        return Outcome(tuple(results), left_files(work))
    finally:
        shutil.rmtree(folder)


def bytes_change(base, head):
    at = first_change(base, head)
    near = slice(max(0, at - EXCERPT_BYTES), at + EXCERPT_BYTES)
    return f"differs at byte {at} ({len(base)} bytes on base, {len(head)} on head): {base[near]!r} on base, {head[near]!r} on head"


def explain(case, base, head):
    changes = []
    for step, a, b in zip(case.steps, base.results, head.results):
        command = f"`weavon {' '.join(step)}`"
        if a.exit != b.exit:
            changes.append(f"{command}: exit code {a.exit} on base, {b.exit} on head")
        for stream, x, y in (("standard output", a.stdout, b.stdout), ("standard error", a.stderr, b.stderr)):
            if x != y:
                changes.append(f"{command}: {stream} {bytes_change(x, y)}")
    for name in sorted(base.files.keys() | head.files.keys()):
        if name not in head.files or name not in base.files:
            changes.append(f"file {name} exists on {'base' if name in base.files else 'head'} only")
        elif base.files[name] != head.files[name]:
            x, y = base.files[name], head.files[name]
            changes.append(f"file {name} " + ("is a folder on one side only" if x is None or y is None else bytes_change(x, y)))
    return [f"native: {case.name}: {change}" for change in changes]


def refuse_void(cases, results):
    """A command that fails for each input compares error messages only."""
    failed, worked = {}, set()
    for case, of_case in zip(cases, results):
        for step, result in zip(case.steps, of_case):
            if result.worked:
                worked.add(step)
            else:
                failed[step] = result
    void = [f"`weavon {' '.join(step)}`: {tail(failed[step].stderr.decode(errors='replace'), 1)}" for step in failed if step not in worked]
    if void:
        raise KitError("native: the base fails for each input of these commands:\n" + "\n".join(void))


def compare_programs(base_program, head_program, cases, scratch, workers=os.cpu_count()):
    def one(numbered):
        number, case = numbered
        folder = Path(scratch) / f"case-{number:04d}"
        base, head = run_case(base_program, case, folder), run_case(head_program, case, folder)
        return base.results, explain(case, base, head)

    with concurrent.futures.ThreadPoolExecutor(workers) as pool:
        done = list(pool.map(one, enumerate(cases)))
    refuse_void(cases, [results for results, _ in done])
    return [change for _, changes in done for change in changes]


def make(argv, **options):
    done = run_limited([str(arg) for arg in argv], f"native: {' '.join(map(str, argv))}", TIMEOUT_SECONDS,
                       env={**OFFLINE_ENV, "PATH": os.environ["PATH"]}, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **options)
    if done.returncode != 0:
        raise KitError(f"native: {' '.join(map(str, argv))} failed:\n{tail(done.stderr.decode(errors='replace'))}")
    return done.stdout


def prepare(program, scratch):
    made = [scratch / "written.pdf", scratch / "written-untagged.pdf"]
    make([program, native_cases.MANUAL, "-o", made[0]])
    make([program, native_cases.MANUAL, "--pdf-standard=none", "-o", made[1]])
    make([sys.executable, "-B", SHIELD_CORPUS, "--out", scratch / "shield"])
    formats = make([program, "--list-output-formats"]).decode().split()
    return native_cases.all_cases(native_cases.pdf_inputs(scratch / "pdf", made), scratch / "shield", formats)


def run(sides, crates):
    build_programs(sides.base)
    build_programs(sides.head)
    base, head = (side.program("debug", "weavon") for side in (sides.base, sides.head))
    scratch = sides.run_dir / "native"
    scratch.mkdir()
    cases = prepare(base, scratch)
    counts = collections.Counter(case.reads_pdf for case in cases)
    print(f"native: {len(cases)} cases, {counts[True]} with a PDF input, {sum(len(case.steps) for case in cases)} commands on each side", file=sys.stderr)
    return compare_programs(base, head, cases, scratch)
