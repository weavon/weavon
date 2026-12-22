#!/usr/bin/env python3
"""Planted-fault check of the limits of weavon-tex.

Each fault removes one gate with one text change. The script applies one
fault, runs the tests of the crate, and restores the file. The tests must
fail, or must not end in time. A fault that passes is a gate without a test.

Usage, from the repository root:

    python3 -B crates/weavon-tex/tools/mutate.py            # all faults
    python3 -B crates/weavon-tex/tools/mutate.py T01 T02    # some faults
    python3 -B crates/weavon-tex/tools/mutate.py --proof    # the faults of PROVED against the Kani proofs
    python3 -B crates/weavon-tex/tools/mutate.py --list

The exit status is 1 when a fault passes, does not apply or does not compile.
"""

import os
import signal
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools"))
from source_anchor import AnchorMissing, Source  # noqa: E402

SRC = "crates/weavon-tex/src"
SECONDS = 120
TESTS = ["cargo", "test", "-q", "-p", "weavon-tex", "--lib", "--tests"]
PROOF = ["cargo", "kani", "-p", "weavon-tex"]
PROVED = ["T01", "T02", "T14", "T20", "T21", "T22", "T23"]

FAULTS = [
    (
        "T01",
        "a step does not make the budget smaller",
        "budget.rs",
        "                self.left = left;\n",
        "                let _ = left;\n",
    ),
    (
        "T02",
        "a run continues with a budget of zero",
        "budget.rs",
        "match self.left.checked_sub(cost.get()) {",
        "match Some(self.left.wrapping_sub(cost.get())) {",
    ),
    (
        "T03",
        "the token source does not pay",
        "engine.rs",
        "        loop {\n            self.charge(1)?;\n            let token = match self.frames",
        "        loop {\n            let token = match self.frames",
    ),
    (
        "T04",
        "the walk to the open file does not pay",
        "engine.rs",
        "        self.charge(self.frames.len() - at)?;\n",
        "",
    ),
    (
        "T05",
        "an expansion in an expansion has no limit",
        "engine.rs",
        "if self.nesting > self.config.limits.nesting {",
        "if false {",
    ),
    (
        "T06",
        "a quantity in a quantity does not count as nesting",
        "scan.rs",
        "self.nested(|engine| engine.scan_quantity_of(token))",
        "self.scan_quantity_of(token)",
    ),
    (
        "T07",
        "the input stack has no limit",
        "engine.rs",
        "if self.open_frames() >= self.config.limits.input_depth {",
        "if false {",
    ),
    (
        "T08",
        "a list that is not complete has no limit",
        "engine.rs",
        "if len >= self.config.limits.pending_tokens {",
        "if false {",
    ),
    (
        "T09",
        "a text has no limit",
        "text.rs",
        "if text.len() > self.size - self.text.len() {",
        "if false {",
    ),
    (
        "T10",
        "the save stack has no limit",
        "store.rs",
        "            self.meters.saved_values.keep(1)?;\n",
        "            let _ = self.meters.saved_values.keep(1);\n",
    ),
    (
        "T11",
        "the open groups have no limit",
        "engine.rs",
        "if self.groups.len() >= self.config.limits.open_blocks {",
        "if false {",
    ),
    (
        "T12",
        "the open conditionals have no limit",
        "conditional.rs",
        "if self.conds.len() >= self.config.limits.open_blocks {",
        "if false {",
    ),
    (
        "T13",
        "the macro table has no limit",
        "token.rs",
        "if self.spellings.len() >= self.limit.min(NAME_MASK as usize) {",
        "if false {",
    ),
    (
        "T14",
        "the live memory has no limit",
        "budget.rs",
        "Some(used) if used <= self.0.limit => {",
        "Some(used) => {",
    ),
    (
        "T15",
        "the output has no limit",
        "files.rs",
        "if self.output_bytes > self.config.limits.output_bytes {",
        "if false {",
    ),
    (
        "T16",
        "the problems have no limit",
        "engine.rs",
        "if self.diagnostics.len() >= self.config.limits.problems {",
        "if false {",
    ),
    (
        "T17",
        "the engine does not read the deadline",
        "engine.rs",
        "Context::check_deadline_at(self.config.limits.deadline).is_err()",
        "false",
    ),
    (
        "T18",
        "a message has no limit before it is complete",
        "text.rs",
        "if size > text.size {",
        "if true {",
    ),
    (
        "T19",
        "a written text does not pay for its length",
        "text.rs",
        "self.charge(out.text.len() - start)?;",
        "self.charge(1)?;",
    ),
    (
        "T20",
        "a vector does not pay for its growth",
        "budget.rs",
        "size_of::<T>());\n        let lease = self.lease.meter.lease(bytes)?;",
        "size_of::<T>());\n        let lease = self.lease.meter.lease(bytes.min(8))?;",
    ),
    (
        "T21",
        "a meter wraps at the largest count",
        "budget.rs",
        "match self.used().checked_add(count) {",
        "match Some(self.used().wrapping_add(count)) {",
    ),
    (
        "T22",
        "a true unit gives a factor of any size",
        "scaled.rs",
        "whole: (whole + part / UNITY).min(Self::TOO_LARGE_IN_EACH_UNIT),",
        "whole: whole + part / UNITY,",
    ),
    (
        "T23",
        "the negative of the smallest width has no value",
        "scaled.rs",
        "width: Scaled(self.width.0.wrapping_neg()),",
        "width: Scaled(-self.width.0),",
    ),
    (
        "T24",
        "a scan has no negative of the smallest number",
        "scan.rs",
        "if negative { size.wrapping_neg() } else { size }",
        "if negative { -size } else { size }",
    ),
    (
        "T25",
        "a page of a table does not pay",
        "store.rs",
        "            self.meters.bytes.keep(PAGE * size_of::<Slot<T>>())?;\n",
        "",
    ),
    (
        "T26",
        "the name of an output file does not pay",
        "files.rs",
        "        self.charge(1 + name.len() / BYTES_PER_STEP)?;\n",
        "",
    ),
    (
        "T27",
        "the text of a problem does not pay",
        "engine.rs",
        "        self.charge(detail.len())?;\n",
        "",
    ),
    (
        "T28",
        "a file search does not pay",
        "files.rs",
        "        self.charge(1 + path.len() / BYTES_PER_STEP)?;\n",
        "",
    ),
    (
        "T29",
        "a short run does not read the deadline",
        "engine.rs",
        "if after <= self.next_deadline_check {",
        "if after % (1 << 16) == 0 {",
    ),
    (
        "T30",
        "the next job does not read the deadline",
        "engine.rs",
        "        self.next_deadline_check = u64::MAX;\n",
        "",
    ),
    (
        "T31",
        "the offset of the clock has no range",
        "engine.rs",
        "            .clamp(-MAX_UTC_OFFSET_MINUTES, MAX_UTC_OFFSET_MINUTES);\n",
        "            .into();\n",
    ),
    (
        "T32",
        "an error message is complete before the clip",
        "execute.rs",
        "return self.report_message(list.tokens());",
        "let text = self.output_text(list.tokens())?;\n"
        "                    return self.report(Problem::ErrorMessage, text);",
    ),
    (
        "T33",
        "the year of the clock has no range",
        "engine.rs",
        "year.clamp(0, MAX_YEAR)",
        "year",
    ),
    (
        "T34",
        "a glue loses the sign of the smallest number",
        "scan.rs",
        "                size if number == i32::MIN && size == -MAX_DIMEN => size,\n",
        "",
    ),
    (
        "T35",
        "a search for a font does not pay for long names",
        "fonts.rs",
        "self.charge(self.fonts.len() * (1 + file.len() / BYTES_PER_STEP))?;",
        "self.charge(self.fonts.len())?;",
    ),
]


def run(command: list[str]) -> tuple[str, str]:
    child = subprocess.Popen(
        command,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )
    try:
        out, err = child.communicate(timeout=SECONDS)
    except subprocess.TimeoutExpired:
        return "found", f"no end after {SECONDS} seconds"
    finally:
        if child.poll() is None:
            os.killpg(child.pid, signal.SIGKILL)
            child.communicate()
    lines = (out + err).splitlines()
    signs = ("FAILED", "has overflowed", "Failed Checks")
    shown = [line for line in lines if any(sign in line for sign in signs)]
    errors = [line for line in lines if line.startswith("error")]
    detail = "; ".join(shown[:3] or errors[:2])
    if any("could not compile" in line for line in errors):
        return "NOT BUILT", detail
    return ("found" if child.returncode else "PASSED"), detail


def main() -> int:
    args = sys.argv[1:]
    if args == ["--list"]:
        for name, fault, path, *_ in FAULTS:
            print(f"{name}  {SRC}/{path}  {fault}")
        return 0
    command = TESTS
    if args == ["--proof"]:
        command, args = PROOF, PROVED
    unknown = set(args) - {fault[0] for fault in FAULTS}
    if unknown:
        print(f"unknown faults: {sorted(unknown)}")
        return 1
    chosen = [fault for fault in FAULTS if not args or fault[0] in args]
    dirty = subprocess.run(
        ["git", "status", "--porcelain", "--", SRC], capture_output=True, text=True
    ).stdout.strip()
    if dirty:
        print(f"commit these files first:\n{dirty}")
        return 1
    result, detail = run(command)
    if result != "PASSED":
        print(f"the check fails with no fault  [{detail}]")
        return 1
    bad = 0
    for name, fault, path, old, new in chosen:
        file = Path(SRC, path)
        source = Source(__file__, file)
        try:
            source.index(old)
            if source.text.count(old) > 1:
                raise AnchorMissing(__file__, file, "(more than one match)")
        except AnchorMissing as error:
            print(f"{name}  NOT APPLIED ({error})  {fault}")
            bad += 1
            continue
        try:
            file.write_text(source.text.replace(old, new), encoding="utf-8")
            result, detail = run(command)
        finally:
            file.write_text(source.text, encoding="utf-8")
        bad += result != "found"
        print(f"{name}  {result}  {fault}  [{detail}]", flush=True)
    print(f"{len(chosen) - bad} of {len(chosen)} faults found")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
