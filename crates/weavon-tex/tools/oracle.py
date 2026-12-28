#!/usr/bin/env python3
"""Compares the engine with the program `etex` as a black box.

    tools/oracle.py record                      write tests/cases/*.out and tests/pdf/*.out
    tools/oracle.py check                       compare the same files
    tools/oracle.py random FOLDER COUNT SEED    write random programs to FOLDER
    tools/oracle.py layouts FOLDER COUNT SEED   write random boxes and pages to FOLDER
    tools/oracle.py papers FOLDER CORPUS        write the preambles of papers to FOLDER
    tools/oracle.py formats FOLDER              write each case to FOLDER, with a format

The environment variable `WEAVON_ORACLE_ETEX` names the `etex` program, which
is part of TeX Live. The tool reads only its output.

The test `oracle` runs the engine on the cases. To run it on the cases of a
different folder, set `WEAVON_TEX_CASES` to the folder.

When a case has a file `NAME.ini`, both programs make a format from this file
and then run `NAME.tex` with the format. A case of `formats` runs one time to
make its format and one time with the format.

CORPUS is a folder with the sources of papers from arXiv, as `ID.tar.gz` and
`ID.tex.gz`. A case has the text of a paper before `\\begin{document}`, with
the definition commands of `latex.inc`.

A result file has the lines of `\\say` and the boxes of `\\showbox` first. Then
it has one line for each problem, with the line number and the text of the
`Problem`. Last, it has the positions of the characters, rules and specials of
each page.

Seven differences stay. The engine accepts character codes above 255. A format
of the engine keeps `\\lpcode` and the other codes of the characters of a font,
and a format of `etex` does not. For
`\\dimen1 287in\\ifdim1pt<2pt \\fi`, `etex` does not report that the dimension
is too large, but it does when `\\relax` follows. The engine always reports it.
For some calculations with the smallest number, -2147483648, `etex` keeps a
result of the wrong sign or zero, for example 1073741824 after
`\\divide\\count1 by 2`. The engine gives the exact result, or it reports a
problem when the result is out of its range. For a box with contents that are
2147483648sp larger than its size, `etex` gives the badness 10000. The engine
reports an overfull box, with the badness 1000000. `etex` ships some pages with a
size or an edge that is not from -1073741823sp to 1073741823sp, and the engine
reports a huge page. When a position in the space of leaders does not fit in 32
bits, `etex` puts copies after the end of the space. The engine puts only the
copies that fit in the space and in 32 bits.
"""

import gzip
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from dvi import pages
from layouts import Layouts
from pdf_text import case_lines
from programs import Programs

CASES = Path(__file__).resolve().parent.parent / "tests" / "cases"
PDF_CASES = CASES.parent / "pdf"

PROBLEMS = [
    ("Improper \\halign inside", "Improper \\halign inside math"),
    ("Misplaced alignment tab", "Misplaced alignment tab, \\cr or \\span"),
    ("Misplaced \\cr", "Misplaced alignment tab, \\cr or \\span"),
    ("Misplaced \\span", "Misplaced alignment tab, \\cr or \\span"),
    ("Undefined control sequence", "Undefined control sequence"),
    ("Use of ", "Use of a macro does not match its definition"),
    ("Argument of ", "Argument of a macro has an extra right brace"),
    ("Paragraph ended before", "Paragraph ended before the arguments of a macro were complete"),
    ("File ended while scanning", "The input ended or an outer macro came before a scan was complete"),
    ("Forbidden control sequence", "The input ended or an outer macro came before a scan was complete"),
    ("Parameters must be numbered", "Parameters must have the numbers 1 to 9 in order"),
    ("You already have nine", "Parameters must have the numbers 1 to 9 in order"),
    ("Illegal parameter number", "Illegal parameter number in a macro definition"),
    ("Missing { inserted", "Missing left brace"),
    ("Missing \\endcsname inserted", "Missing \\endcsname"),
    ("Missing control sequence inserted", "Missing control sequence"),
    ("Missing number, treated", "Missing number, treated as zero"),
    ("Missing = inserted", "Missing relation, treated as an equals sign"),
    ("Missing `to' inserted", "Missing `to`"),
    ("Improper alphabetic constant", "Improper alphabetic constant"),
    ("Number too big", "Number too big"),
    ("Dimension too large", "Dimension too large"),
    ("Illegal unit of measure", "Illegal unit of measure"),
    ("Incompatible glue units", "Incompatible glue units"),
    ("Incompatible magnification", "\\mag has a different value or is not from 1 to 32768"),
    ("Illegal magnification", "\\mag has a different value or is not from 1 to 32768"),
    ("Bad register code", "Bad register code"),
    ("Bad number", "Invalid code"),
    ("Bad match number", "Invalid code"),
    ("Bad space factor", "Invalid code"),
    ("Bad \\prevgraf", "Invalid code"),
    ("Bad interaction mode", "Invalid code"),
    ("Improper `at' size", "Invalid code"),
    ("Font \\f has only", "Invalid code"),
    ("Font \\nullfont has only", "Invalid code"),
    ("Missing font identifier", "Missing font identifier"),
    ("Improper \\", "The command is not allowed here"),
    ("Bad character code", "Invalid code"),
    ("Bad mathchar", "Invalid code"),
    ("Bad delimiter code", "Invalid code"),
    ("Missing delimiter", "Missing delimiter"),
    ("Invalid code", "Invalid code"),
    ("Arithmetic overflow", "Arithmetic overflow"),
    ("Missing ) inserted for expression", "Missing right parenthesis in an expression"),
    ("Extra \\endgroup", "The end of a group does not match its start"),
    ("Missing \\right", "The end of a group does not match its start"),
    ("Extra \\right", "Extra \\middle or \\right"),
    ("Extra \\middle", "Extra \\middle or \\right"),
    ("Extra \\endcsname", "The command is not allowed here"),
    ("Extra \\", "Extra \\else, \\or or \\fi"),
    ("Incomplete \\", "The input ended in a conditional"),
    ("You can't use `\\unless'", "\\unless needs a conditional that is true or false"),
    ("You can't use a prefix", "A prefix cannot apply to this command"),
    ("You can't use `\\long' or", "A prefix cannot apply to this command"),
    ("You can't use `", "The command is not allowed here"),
    ("Extra }", "The end of a group does not match its start"),
    ("Too many }", "The end of a group does not match its start"),
    ("Missing } inserted", "The end of a group does not match its start"),
    ("Missing \\endgroup inserted", "The end of a group does not match its start"),
    ("Text line contains an invalid", "The input has an invalid character"),
    ("I can't find file", "File not found"),
    ("Please use \\mathaccent", "The command is not allowed here"),
    ("Misplaced ", "The command is not allowed here"),
    ("Unbalanced write command", "\\write needs a balanced text"),
    ("A <box> was supposed to be here", "Missing box"),
    ("Missing $", "Missing math shift character"),
    ("Display math should end with", "Missing math shift character"),
    ("own ", "\\errmessage"),
    ("Missing # inserted", "Missing # in alignment preamble"),
    ("Output loop", "The output routine did not ship a page many times"),
    ("Incompatible list", "The list of a box does not agree with the current list"),
    ("You can't \\insert", "\\insert255 is not possible"),
    ("Math formula deleted", "Math formula deleted because of insufficient fonts"),
    ("Ambiguous;", "Ambiguous fraction"),
    ("Patterns can be loaded only by INITEX", "Too late for \\patterns"),
]

SAME_PROBLEMS = [
    "Leaders not followed by proper glue", "Improper discretionary list",
    "Illegal math \\discretionary", "Discretionary list is too long", "Infinite glue shrinkage",
    "Improper \\hyphenation", "Bad \\patterns", "Too late for \\patterns", "Duplicate pattern",
    "Not a letter", "Insertions can only be added to a vbox", "\\vsplit needs a \\vbox",
    "\\box255 is not void", "Output routine did not use all of \\box255",
    "Unbalanced output routine", "Huge page cannot be shipped out", "Only one # is allowed per tab",
    "Interwoven alignment preambles are not allowed", "Extra alignment tab", "Missing \\cr",
    "Double superscript", "Double subscript", "Limit controls must follow a math operator",
]

STOPS = (
    "(That makes 100 errors",
    "! TeX capacity exceeded",
    "! Interwoven",
    "! Emergency stop",
)


def problem_text(text):
    if text.startswith("Font ") and "not loadable" in text:
        is_bad = "Bad metric" in text
        return "The metrics of a font are not correct" if is_bad else "File not found"
    if re.match(r"\\(text|script|scriptscript)font \d+ is undefined", text):
        return "A math font family has no font"
    same = (ours for ours in SAME_PROBLEMS if text.startswith(ours))
    other = (ours for theirs, ours in PROBLEMS if text.startswith(theirs))
    return next(same, None) or next(other, text)


def page_lines(folder, name):
    path = Path(folder, name).with_suffix(".pdf")
    if path.exists():
        lines = case_lines(path)
        path.unlink()
        return lines
    path = path.with_suffix(".dvi")
    if not path.exists():
        return []
    metrics = lambda font: Path(folder, f"{font}.tfm").read_bytes()
    text = "".join(pages(path.read_bytes(), metrics))
    path.unlink()
    return text.splitlines()


def etex_result(folder, name):
    program = os.environ.get("WEAVON_ORACLE_ETEX")
    if not program:
        sys.exit("oracle: set WEAVON_ORACLE_ETEX to the path of etex")
    environment = dict(
        os.environ,
        TEXINPUTS=".",
        TFMFONTS=".",
        max_print_line="100000",
        error_line="254",
        half_error_line="238",
    )

    def run(*arguments):
        done = subprocess.run(
            [program, "-interaction=nonstopmode", *arguments],
            cwd=folder,
            env=environment,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            timeout=5,
            check=False,
        )
        return done.stdout.decode("utf-8", "replace").split("\n")

    stem = Path(name).stem
    if Path(folder, f"{stem}.ini").exists():
        run("-ini", "-etex", f"{stem}.ini")
        if not Path(folder, f"{stem}.fmt").exists():
            return None
        lines = run(f"-fmt={stem}", name)
    else:
        lines = run("-ini", "-etex", name)
    if any(line.startswith(STOPS) for line in lines):
        return None
    said, problems = [], []
    source = Path(folder, name).read_text(encoding="utf-8")
    pending = None
    runaway = in_box = False
    for line in lines:
        in_box = line.startswith("> \\box") or (in_box and line != "")
        if in_box:
            said.append(line)
            continue
        # `etex` shows the text of a scan that did not end in the next line.
        skip, runaway = runaway, line.startswith("Runaway ")
        if skip and not line.startswith("! "):
            continue
        if line.startswith(">>"):
            said.append(line)
        elif line.startswith("! "):
            text = line[2:]
            if not text.startswith((" ==>", "OK")):
                pending = problem_text(text)
        elif pending and (number := re.match(r"(l\.(\d+) |<\*> )", line)):
            problems.append(f"! {number.group(2) or 0}: {pending}")
            pending = None
        elif re.search(r"\(\\end occurred inside a group", line):
            problems.append("! end: The input ended in a group")
        elif re.search(r"\(\\end occurred when ", line):
            problems.append("! end: The input ended in a conditional")
            break
    # `etex` counts the lines of `\scantokens`, and the engine gives the line
    # of the file.
    if "\\scantokens" in source:
        problems = [re.sub(r"^! \w+", "!", problem) for problem in problems]
    return said + problems + page_lines(folder, name)


def with_copy(cases, work):
    with tempfile.TemporaryDirectory() as folder:
        for path in [*CASES.glob("*.tfm"), *cases.iterdir()]:
            if path.suffix != ".out":
                shutil.copy(path, folder)
        return work(folder)


def record(write):
    different = 0
    for case in sorted(CASES.glob("*.tex")) + sorted(PDF_CASES.glob("*.tex")):
        lines = with_copy(case.parent, lambda folder: etex_result(folder, case.name))
        text = "\n".join(lines) + "\n"
        result = case.with_suffix(".out")
        if write:
            result.write_text(text, encoding="utf-8")
        elif not result.exists() or result.read_text(encoding="utf-8") != text:
            print(f"{result.name} is different from the output of etex")
            different += 1
    return different


def write_cases(folder, sources, has_format=False):
    folder.mkdir(parents=True, exist_ok=True)
    for path in [*CASES.glob("*.inc"), *CASES.glob("*.tfm")]:
        shutil.copy(path, folder)

    def write(name):
        case = folder / f"{name}.tex"
        case.write_text(sources[name], encoding="utf-8")
        if has_format:
            case.with_suffix(".ini").write_text("\\let\\end=\\dump " + sources[name], encoding="utf-8")
        try:
            lines = etex_result(folder, case.name)
        except subprocess.TimeoutExpired:
            lines = None
        if lines is None:
            case.unlink()
            return 0
        case.with_suffix(".out").write_text("\n".join(lines) + "\n", encoding="utf-8")
        return 1

    with ThreadPoolExecutor(4) as pool:
        written = sum(pool.map(write, sources))
    # A case can write a file with the ending `.tex`.
    for path in folder.glob("*.tex"):
        if path.stem not in sources:
            path.unlink()
    print(f"wrote {written} cases, and etex stopped early in {len(sources) - written}")


def random_sources(kind, count, seed):
    return {f"random-{n}": kind(n).program() for n in range(seed, seed + count)}


def paper_files(path):
    if path.name.endswith(".tex.gz"):
        return {"main.tex": gzip.decompress(path.read_bytes())}
    with tarfile.open(path) as archive:
        return {
            member.name.removeprefix("./"): archive.extractfile(member).read()
            for member in archive
            if member.isfile() and member.name.endswith((".tex", ".ltx"))
        }


# The start of the document. Some packages have the text in a definition.
BODY = re.compile(r"^\s*\\begin\s*\{document\}", re.M)


def preamble(files):
    """The text before `\\begin{document}`, with the files that it reads.

    The case has ASCII characters only, because the result files have the text
    of the terminal, which is not the text of the file for other characters.
    """
    texts = {name: text.decode("ascii", "replace") for name, text in files.items()}
    main = max(texts.values(), key=lambda text: BODY.search(text) is not None)

    def include(match):
        name = match.group(1).strip()
        return texts.get(name, texts.get(f"{name}.tex", match.group()))

    text = BODY.split(main)[0]
    for _ in range(3):
        text = re.sub(r"^\s*\\input\s*\{([^}]+)\}", include, text, flags=re.M)
    return "\\input latex.inc\n" + text.replace("\ufffd", "?") + "\n\\pdfoutput=0 \\begin{document}\n"


def paper_sources(corpus):
    papers = sorted(corpus.glob("*.tar.gz")) + sorted(corpus.glob("*.tex.gz"))
    return {re.sub(r"\.t\w+\.gz$", "", path.name): preamble(paper_files(path)) for path in papers}


def own_sources():
    cases = [case for case in CASES.glob("*.tex") if not case.with_suffix(".ini").exists()]
    return {case.stem: case.read_text(encoding="utf-8") for case in cases}


if __name__ == "__main__":
    command = sys.argv[1:2]
    if command == ["record"]:
        record(write=True)
    elif command == ["check"]:
        sys.exit(1 if record(write=False) else 0)
    elif command in (["random"], ["layouts"]) and len(sys.argv) == 5:
        kind = Layouts if command == ["layouts"] else Programs
        write_cases(Path(sys.argv[2]), random_sources(kind, int(sys.argv[3]), int(sys.argv[4])))
    elif command == ["papers"] and len(sys.argv) == 4:
        write_cases(Path(sys.argv[2]), paper_sources(Path(sys.argv[3])))
    elif command == ["formats"] and len(sys.argv) == 3:
        write_cases(Path(sys.argv[2]), own_sources(), has_format=True)
    else:
        sys.exit(__doc__)
