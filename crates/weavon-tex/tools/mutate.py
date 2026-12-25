#!/usr/bin/env python3
"""Planted-fault check of the limits of weavon-tex.

Each fault removes one gate with one text change. The script applies one
fault, runs the tests of the crate, and restores the file. The tests must
fail, or must not end in time. A fault that passes is a gate without a test.
When the tests do not find a fault of PROVED, the Kani proofs have to find it.

The faults of FAULTS have a name such as T01. The script also makes one fault
from each line that pays for a loop or checks a value of a format. The name of
such a fault is the file and the line, for example `pack.rs:210`.

Usage, from the repository root:

    python3 -B crates/weavon-tex/tools/mutate.py            # all faults
    python3 -B crates/weavon-tex/tools/mutate.py T01 T02    # some faults
    python3 -B crates/weavon-tex/tools/mutate.py --gates    # the faults that the script makes
    python3 -B crates/weavon-tex/tools/mutate.py --proof    # the faults of PROVED against the Kani proofs
    python3 -B crates/weavon-tex/tools/mutate.py --list

The exit status is 1 when a fault passes, does not apply or does not compile.
"""

import os
import re
import signal
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools"))
from source_anchor import AnchorMissing, Source  # noqa: E402

SRC = "crates/weavon-tex/src"
SECONDS = 900
# The tests of the limits come first, because they find most faults.
FAST = ["cargo", "test", "-q", "-p", "weavon-tex", "--config", "profile.test.opt-level=1"]
TESTS = [[*FAST, "--test", "limits", "--test", "format"], [*FAST, "--lib", "--tests"]]
PROOF = [["cargo", "kani", "-p", "weavon-tex"]]
PROVED = ["T01", "T02", "T14", "T20", "T21", "T22", "T23", "T41", "T45"]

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
        "        self.nested(|engine| match engine.cmd(token) {\n"
        "            Cmd::Primitive(Primitive::Query(query)) => engine.scan_query(query).map(Some),\n"
        "            cmd => engine.scan_quantity_of(token, cmd),\n"
        "        })\n",
        "        match self.cmd(token) {\n"
        "            Cmd::Primitive(Primitive::Query(query)) => self.scan_query(query).map(Some),\n"
        "            cmd => self.scan_quantity_of(token, cmd),\n"
        "        }\n",
    ),
    (
        "T07",
        "the input stack has no limit",
        "engine.rs",
        "if self.drop_ended_frames() >= self.config.limits.input_depth {",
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
        "        Context::check_deadline_at(self.config.limits.deadline)\n"
        "            .map_err(|_| Halt::Limit(Limit::Deadline))\n",
        "        Ok(())\n",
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
        "        if pages[number].is_none() {\n"
        "            self.meters.bytes.keep(PAGE * size_of::<Slot<T>>())?;\n",
        "        if pages[number].is_none() {\n",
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
        "if self.budget.left() <= self.next_poll {",
        "if self.budget.left() % (1 << 16) == 0 {",
    ),
    (
        "T30",
        "the next job does not read the deadline",
        "engine.rs",
        "        self.next_poll = u64::MAX;\n",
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
    (
        "T36",
        "a box in a box has no limit",
        "pack.rs",
        "if nodes.level() >= self.config.limits.box_nesting {",
        "if false {",
    ),
    (
        "T37",
        "a box in a box of a format has no limit",
        "stored.rs",
        "input.levels.checked_sub(1)",
        "Some(input.levels)",
    ),
    (
        "T38",
        "a format of a different version loads",
        "format.rs",
        "if *found != version() {",
        "if false {",
    ),
    (
        "T40",
        "a run that did not end saves a format",
        "format.rs",
        "self.ended && ",
        "",
    ),
    (
        "T41",
        "a program in a format can read after its end",
        "stored.rs",
        "Macro::is_program(&code, replacement_start)",
        "true",
    ),
    (
        "T42",
        "the kept problems of boxes have no limit",
        "pack.rs",
        "if self.bad_boxes.len() < self.config.limits.problems {",
        "if true {",
    ),
    (
        "T43",
        "the step of a pattern can be zero",
        "canvas.rs",
        "if dx.min(dy) >= 1.0 => {",
        "=> {",
    ),
    (
        "T44",
        "the items of a pattern do not count for the output",
        "canvas.rs",
        "self.add_output(size_of::<Tiles>() + inner.len() * size_of::<Item>())?;",
        "self.add_output(size_of::<Tiles>())?;",
    ),
    (
        "T45",
        "a count in a format can be larger than the rest of the file",
        "format.rs",
        "        require(count <= self.rest.len())?;\n",
        "",
    ),
    (
        "T46",
        "the space of leaders has 32 bits",
        "ship.rs",
        "let space = space + LEADER_SLACK;",
        "let space = i64::from((space + LEADER_SLACK) as i32);",
    ),
    (
        "T47",
        "a box that is much too large is not overfull",
        "pack.rs",
        "BoxSpec::To(size) => (size, size.excess_over(natural)),",
        "BoxSpec::To(size) => (size, i64::from((size - natural).0)),",
    ),
    (
        "T48",
        "a page can have a size that is too small",
        "ship.rs",
        "within(*size, MAX_DIMEN).is_none()",
        "*size > i64::from(MAX_DIMEN)",
    ),
    (
        "T49",
        "an offset hides the width of a page",
        "ship.rs",
        "[height, depth, height + depth, width]",
        "[height, depth, height + depth]",
    ),
    (
        "T50",
        "a page can have a lower edge that is too large",
        "ship.rs",
        "            down + height + depth,\n",
        "",
    ),
    (
        "T51",
        "a font in a format can have the name of a command",
        "format.rs",
        "engine.names.is_hidden(name) && identifiers.insert(name)",
        "identifiers.insert(name)",
    ),
    (
        "T52",
        "two fonts in a format can have the same name",
        "format.rs",
        "engine.names.is_hidden(name) && identifiers.insert(name)",
        "engine.names.is_hidden(name) && (identifiers.insert(name) || true)",
    ),
    (
        "T53",
        "a ratio in a format has no limit",
        "stored.rs",
        "ratio.abs() <= LARGEST_GLUE_RATIO",
        "ratio.is_finite()",
    ),
    (
        "T54",
        "the copy of a list in a format does not count",
        "stored.rs",
        "let mut items = MeteredVec::new(&input.meter);",
        "let meter = crate::budget::Meter::new(usize::MAX, Limit::LiveBytes);\n"
        "    let mut items = MeteredVec::new(&meter);",
    ),
    (
        "T55",
        "the copy of a text in a format does not need room",
        "stored.rs",
        "        input.meter.check_room(text.len())?;\n",
        "",
    ),
    (
        "T56",
        "a program can read a file of each folder",
        "files.rs",
        "if !has_file || !is_relative_entry_name(name.as_bytes()) {",
        "if !has_file {",
    ),
    (
        "T57",
        "an offset hides the height of a page",
        "ship.rs",
        "[height, depth, height + depth, width]",
        "[height, depth, width]",
    ),
    (
        "T58",
        "an offset hides the baseline of a page",
        "ship.rs",
        "            down + height,\n",
        "",
    ),
    (
        "T59",
        "a copy in leaders can have a position that does not fit in 32 bits",
        "ship.rs",
        "(start + space).min(i64::from(i32::MAX)) - size",
        "start + space - size",
    ),
    (
        "T60",
        "glue of a cell changes its direction",
        "align.rs",
        "let excess = size.excess_over(natural);",
        "let excess = i64::from((size - natural).0);",
    ),
    (
        "T61",
        "a page that is much too large is not too late for a break",
        "page.rs",
        "let excess = self.height.excess_over(goal);",
        "let excess = i64::from((self.height - goal).0);",
    ),
    (
        "T62",
        "a line that is much too large is not too late for a break",
        "paragraph.rs",
        "let excess = line.width.excess_over(width);",
        "let excess = i64::from((line.width - width).0);",
    ),
    (
        "T63",
        "the rest of the last line has 32 bits",
        "paragraph.rs",
        "Scaled((-excess).clamp(i32::MIN.into(), i32::MAX.into()) as i32)",
        "width - line.width",
    ),
    (
        "T64",
        "a name without a file goes to the host with an extension",
        "files.rs",
        "if !has_file || !is_relative_entry_name(name.as_bytes()) {",
        "if !is_relative_entry_name(name.as_bytes()) {",
    ),
    (
        "T65",
        "the name of a font can end a paragraph",
        "execute.rs",
        "&& !self.names.is_hidden(name)",
        "&& true",
    ),
    (
        "T66",
        "the engine does not read the cancel token",
        "engine.rs",
        "if cancel.is_some_and(CancelToken::is_cancelled) {",
        "if false {",
    ),
    (
        "T67",
        "a display page does not pay for its parts",
        "display_list.rs",
        "        self.engine.charge(count + text)?;\n",
        "",
    ),
    (
        "T68",
        "a display page does not count as live bytes",
        "display_list.rs",
        "        self.engine.meter.lease(size)\n",
        "        self.engine.meter.lease(size.min(1))\n",
    ),
    (
        "T69",
        "a value of a special can have any number of values in each other",
        "values.rs",
        "let depth = depth.checked_sub(1)?;",
        "let depth = depth.max(2) - 1;",
    ),
    (
        "T70",
        "a special of any length can have a meaning",
        "special.rs",
        "if text.len() > MAX_SPECIAL_BYTES {",
        "if false {",
    ),
    (
        "T71",
        "a form does not count as a box in a box",
        "pdf/scan.rs",
        "                let level = level + 1;\n",
        "                let level = level - level;\n",
    ),
    (
        "T72",
        "the text of a literal does not count for the output",
        "pdf/literal.rs",
        "        self.add_output(text.len())?;\n",
        "",
    ),
    (
        "T73",
        "a page tree with a loop has no end",
        "pdf/pages.rs",
        "if std::mem::replace(&mut seen[index], true) {",
        "if seen[index] {",
    ),
    (
        "T74",
        "the values of a text of any length fit in the memory",
        "values.rs",
        "        self.meter.check_room(bytes * size_of::<Value>())\n",
        "        Ok(())\n",
    ),
    (
        "T75",
        "a number of a literal has no range",
        "canvas.rs",
        "    Scaled(value.clamp(-max, max) as i32)\n",
        "    Scaled(value as i64 as i32)\n",
    ),
    (
        "T76",
        "a picture can have no size",
        "pdf/image.rs",
        "sizes.iter().all(|size| Scaled::ZERO < *size)",
        "sizes.iter().all(|size| Scaled::ZERO <= *size)",
    ),
    (
        "T77",
        "the program can end the PDF mode after the first page",
        "pdf/mod.rs",
        "        let fixed = *self.pdf.makes_pdf.get_or_insert(asked > 0);\n",
        "        let fixed = *self.pdf.makes_pdf.insert(asked > 0);\n",
    ),
    (
        "T78",
        "the texts of a color stack do not count as live bytes",
        "pdf/ship.rs",
        "                values.outer.push(outer)?;\n",
        "                let _ = values.outer.push(outer);\n",
    ),
    (
        "T79",
        "the text of a PDF object does not count for the output",
        "pdf/ship.rs",
        "        self.add_output(size_of::<PdfObject>() + contents.len() + entries)?;\n",
        "",
    ),
    (
        "T80",
        "a run that has PDF objects saves a format",
        "pdf/mod.rs",
        "if !is_empty || *makes_pdf == Some(true) {",
        "if false {",
    ),
    (
        "T81",
        "a program of graphics can end a scope that it did not start",
        "display_list.rs",
        "        let Some(left) = self.open_scopes.checked_sub(1) else {\n            return false;\n        };\n",
        "        let left = self.open_scopes.saturating_sub(1);\n",
    ),
    (
        "T82",
        "each color stack starts each page",
        "pdf/mod.rs",
        "        if starts_page {\n",
        "        if starts_page || true {\n",
    ),
    (
        "T83",
        "a word in a string ends an object of a PDF file",
        "pdf/pages.rs",
        "if !matches!(first, b'(' | b'/' | b'%')",
        "if *first > 0",
    ),
]

# A line that is a complete statement and only pays or checks.
GATE = re.compile(r"(?m)^( *)(?:[\w.]+\.charge|require)(\(.*\))\?;\n")


def replace_once(file: Path, old: str, new: str):
    def change(text: str) -> str:
        Source(__file__, file).index(old)
        if text.count(old) > 1:
            raise AnchorMissing(__file__, file, "(more than one match)")
        return text.replace(old, new)

    return change


def hand_written() -> list:
    return [
        (name, fault, Path(SRC, path), replace_once(Path(SRC, path), old, new))
        for name, fault, path, old, new in FAULTS
    ]


def gates() -> list:
    found = []
    known = {old.strip() for _, _, _, old, _ in FAULTS}
    for file in sorted(Path(SRC).rglob("*.rs")):
        text = file.read_text(encoding="utf-8")
        for match in GATE.finditer(text):
            if match.group().strip() in known:
                continue
            line = text.count("\n", 0, match.start()) + 1
            start, end = match.span()
            # The values stay, because a gate can also have an effect.
            unused = match.expand(r"\1let _ = \2;\n")
            found.append(
                (
                    f"{file.relative_to(SRC)}:{line}",
                    match.group().strip(),
                    file,
                    lambda text, start=start, end=end, unused=unused: (
                        text[:start] + unused + text[end:]
                    ),
                )
            )
    return found


def run(commands: list[list[str]]) -> tuple[str, str]:
    for command in commands:
        result, detail = run_one(command)
        if result != "PASSED":
            break
    return result, detail


def run_one(command: list[str]) -> tuple[str, str]:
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
        for name, fault, file, _ in [*hand_written(), *gates()]:
            print(f"{name}  {file}  {fault}")
        return 0
    commands, faults = TESTS, [*hand_written(), *gates()]
    if args == ["--proof"]:
        commands, args = PROOF, PROVED
    if args == ["--gates"]:
        faults, args = gates(), []
    unknown = set(args) - {fault[0] for fault in faults}
    if unknown:
        print(f"unknown faults: {sorted(unknown)}")
        return 1
    chosen = [fault for fault in faults if not args or fault[0] in args]
    dirty = subprocess.run(
        ["git", "status", "--porcelain", "--", SRC], capture_output=True, text=True
    ).stdout.strip()
    if dirty:
        print(f"commit these files first:\n{dirty}")
        return 1
    result, detail = run(commands)
    if result != "PASSED":
        print(f"the check fails with no fault  [{detail}]")
        return 1
    bad = 0
    for name, fault, file, change in chosen:
        text = file.read_text(encoding="utf-8")
        try:
            faulty = change(text)
        except AnchorMissing as error:
            print(f"{name}  NOT APPLIED ({error})  {fault}")
            bad += 1
            continue
        try:
            file.write_text(faulty, encoding="utf-8")
            proof = PROOF if commands is TESTS and name in PROVED else []
            result, detail = run(commands + proof)
        finally:
            file.write_text(text, encoding="utf-8")
        bad += result != "found"
        print(f"{name}  {result}  {fault}  [{detail}]", flush=True)
    print(f"{len(chosen) - bad} of {len(chosen)} faults found")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
