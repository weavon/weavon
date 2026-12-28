"""Part `bytes` checks that the two debug programs write the same bytes for a fixed set of inputs.

The inputs are the documents in `$WEAVON_CORPUS` (with the format that the corpus
manifest names) and the files in `conformance/fixtures/files`. Each input goes to
each target. A run is equal when the exit code, the standard error output and the
bytes of the output file are equal.
"""

import concurrent.futures
import dataclasses
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import NamedTuple

from part_conformance import build_programs
from sides import REPO, KitError, entries, load_module, run_limited

NAME = "bytes"
TARGETS = ("json", "html", "markdown", "docx", "epub", "odt", "pdf")
SOURCE_DATE_EPOCH = "1700000000"
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"
TIMEOUT_SECONDS = 120
FIXTURES = Path("conformance/fixtures/files")
OFFLINE_ENV = {"HOME": "/var/empty", "LANG": "C.UTF-8", "SOURCE_DATE_EPOCH": SOURCE_DATE_EPOCH}
CURL_TRIPWIRE = '#!/bin/sh\nfor url; do :; done\necho "$url" >> "$0.called"\nexit 7\n'


@dataclasses.dataclass(frozen=True)
class Job:
    path: Path
    input_format: str | None
    target: str

    @property
    def label(self):
        return f"{self.path.name} -> {self.target}"


@dataclasses.dataclass(frozen=True)
class Outcome:
    exit: int
    stderr: bytes
    output: bytes | None


def corpus_documents(corpus):
    corpuslib = load_module("same_behaviour_corpuslib", REPO / "tools" / "corpus" / "corpuslib.py")
    documents = corpuslib.parse_manifest(corpuslib.MANIFEST.read_text(encoding="utf-8"))
    return [(corpus / d.file_name, d.format) for d in documents if (corpus / d.file_name).is_file()]


def jobs(corpus=None, fixtures=REPO / FIXTURES, targets=TARGETS):
    inputs = [(path, None) for path in entries(fixtures) if path.is_file()]
    if corpus is not None:
        inputs += corpus_documents(corpus)
    ordered = sorted(inputs, key=lambda item: item[0].name)
    return [Job(path, input_format, target) for path, input_format in ordered for target in targets]


class Block(NamedTuple):
    env: dict
    fetched: Path


def block_network(folder):
    curl = Path(folder) / "bin" / "curl"
    curl.parent.mkdir()
    curl.write_text(CURL_TRIPWIRE, encoding="utf-8")
    curl.chmod(0o755)
    return Block({"PATH": f"{curl.parent}:{SYSTEM_PATH}", "WEAVON_OFFLINE": "1"}, Path(f"{curl}.called"))


def refuse_network(block, label, program):
    if block.fetched.is_file():
        raise KitError(
            f"{label}: {program} tried the network ({block.fetched.read_text().split()[0]}) "
            "with WEAVON_OFFLINE=1. The offline block does not work, so the kit does not compare this case."
        )


def convert(program, job):
    argv = [str(program), *(["-f", job.input_format] if job.input_format else []), str(job.path), "-t", job.target, "-o", "out"]
    with tempfile.TemporaryDirectory(prefix="same-behaviour-run-") as folder:
        block = block_network(folder)
        env = {**OFFLINE_ENV, **block.env}
        done = run_limited(argv, f"bytes: {job.label}: {program}", TIMEOUT_SECONDS, cwd=folder, env=env,
                           stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        refuse_network(block, f"bytes: {job.label}", program)
        out = Path(folder) / "out"
        return Outcome(done.returncode, done.stderr, out.read_bytes() if out.is_file() else None)


def first_change(base, head):
    return next((at for at, (a, b) in enumerate(zip(base, head)) if a != b), min(len(base), len(head)))


def explain(base, head):
    if base.exit != head.exit:
        return f"exit code {base.exit} on base, {head.exit} on head"
    if base.stderr != head.stderr:
        return "standard error differs"
    if base.output == head.output:
        return None
    if base.output is None or head.output is None:
        return "only one side writes the output file"
    return f"output differs at byte {first_change(base.output, head.output)} ({len(base.output)} bytes on base, {len(head.output)} on head)"


def compare_programs(base_program, head_program, work, workers=None):
    def one(job):
        reason = explain(convert(base_program, job), convert(head_program, job))
        return f"bytes: {job.label}: {reason}" if reason else None

    with concurrent.futures.ThreadPoolExecutor(workers or min(4, os.cpu_count() or 1)) as pool:
        return [text for text in pool.map(one, work) if text]


def run(sides, crates):
    build_programs(sides.base)
    build_programs(sides.head)
    corpus = os.environ.get("WEAVON_CORPUS")
    corpus = Path(corpus) if corpus and Path(corpus).is_dir() else None
    if corpus is None:
        print("bytes: WEAVON_CORPUS is not set. Only the fixture set runs.", file=sys.stderr)
    work = jobs(corpus)
    print(f"bytes: {len(work)} conversions", file=sys.stderr)
    return compare_programs(sides.base.program("debug", "weavon"), sides.head.program("debug", "weavon"), work)
