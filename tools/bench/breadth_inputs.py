"""The documents and the job list of the breadth benchmark (breadth.py).

Each document comes from one section of text, so all formats hold equal
content. The declared Pandoc writes the document in each format that it can
write. `RECORDS` holds a small text for each format that Pandoc can only read,
and `workbook` writes the XLSX file.
"""

from __future__ import annotations

import csv
import dataclasses
import hashlib
import os
import pathlib
import subprocess
import zipfile
from collections.abc import Callable, Sequence

import make_inputs

MATRIX_SCALES = (50, 100, 200)
BOOK_SCALE = 830
LARGE_SCALE = 7_800
PDF_SCALE = 585
INPUT_DATE = "1767225600"

OUTPUT_NAMES = {"chunkedhtml": "out.zip", "pdf": "out.pdf"}
REFERENCE_FORMATS = frozenset({"bibtex", "biblatex", "csljson"})
NOT_IN_MATRIX = frozenset({"pdf"})


@dataclasses.dataclass(frozen=True)
class Records:
    """A document that repeats one record between a start and an end."""

    record: str
    start: str = ""
    between: str = ""
    end: str = ""

    def text(self, scale: int) -> str:
        parts = (self.record.replace("{n}", str(n)) for n in range(1, scale + 1))
        return self.start + self.between.join(parts) + self.end


_PROSE = (
    "The station moves water from the lower tank to the upper tank. Read the operating limits before you "
    "start pump {n}. Each pump has a status word and a counter. Do not run a pump with the outlet valve closed. "
    "The pump becomes hot and the seal can fail."
)
_BIB = """\
@article{flow{n},
  author = {Smith, Anna and Jones, Bob},
  title = {The flow of water in pump {n}},
  journal = {Journal of Pump Stations},
  year = {2020},
  volume = {12},
  number = {3},
  pages = {101--117},
  doi = {10.1000/pump.{n}},
}

"""

RECORDS = {
    "biblatex": Records(_BIB.replace("journal =", "journaltitle =").replace("year = {2020}", "date = {2020-05}")),
    "bibtex": Records(_BIB),
    "bits": Records(
        '<book-part id="p{n}"><book-part-meta><title-group><title>Part {n}</title></title-group></book-part-meta><body>'
        f"<sec><title>Start procedure {{n}}</title><p>{_PROSE} <bold>Stop</bold> and <italic>wait</italic>.</p>"
        "<list list-type=\"bullet\"><list-item><p>Open the inlet valve.</p></list-item><list-item><p>Push the start "
        "button.</p></list-item></list></sec></body></book-part>\n",
        start='<?xml version="1.0" encoding="utf-8"?>\n<book><book-body>\n',
        end="</book-body></book>\n",
    ),
    "creole": Records(
        f"= Part {{n}}\n\n{_PROSE} **Stop** and //wait//. See [[https://example.com/{{n}}|the manual]].\n\n"
        "* Open the inlet valve.\n* Push the start button.\n\n|=Item|=Part|\n|Pump|P-100-{n}|\n|Valve|V-220|\n\n"
        "{{{\nflow = level * area\n}}}\n\n"
    ),
    "csljson": Records(
        '{"id":"flow{n}","type":"article-journal","author":[{"family":"Smith","given":"Anna"},{"family":"Jones",'
        '"given":"Bob"}],"title":"The flow of water in pump {n}","container-title":"Journal of Pump Stations",'
        '"volume":"12","issue":"3","page":"101-117","DOI":"10.1000/pump.{n}","issued":{"date-parts":[[2020,5]]}}',
        start="[", between=",\n", end="]\n",
    ),
    "csv": Records('Pump,P-100-{n},2,"Duty, standby"\nValve,V-220-{n},6,Ball type\nSensor,S-31-{n},4,Level\n' * 4,
                   start="Item,Part number,Quantity,Note\n"),
    "endnotexml": Records(
        '<record><rec-number>{n}</rec-number><ref-type name="Journal Article">17</ref-type><contributors><authors>'
        "<author>Smith, Anna</author><author>Jones, Bob</author></authors></contributors><titles><title>The flow of "
        "water in pump {n}</title><secondary-title>Journal of Pump Stations</secondary-title></titles><pages>101-117"
        "</pages><volume>12</volume><number>3</number><dates><year>2020</year></dates></record>\n",
        start='<?xml version="1.0" encoding="UTF-8"?>\n<xml><records>\n',
        end="</records></xml>\n",
    ),
    "mdoc": Records(
        f".Sh PART {{n}}\n{_PROSE}\n.Pp\nUse\n.Nm pump\nwith\n.Fl v\nand\n.Ar level .\n.Bl -bullet\n.It\nOpen the inlet "
        "valve.\n.It\nPush the start button.\n.El\n.Bd -literal\nflow = level * area\n.Ed\n",
        start=".Dd December 1, 2026\n.Dt PUMP 1\n.Os\n.Sh NAME\n.Nm pump\n.Nd control a pump station\n",
    ),
    "pod": Records(
        f"=head1 Part {{n}}\n\n{_PROSE} B<Stop> and I<wait>. Use C<AUTO>. See L<the manual|https://example.com/{{n}}>.\n\n"
        "=over 4\n\n=item * Open the inlet valve.\n\n=item * Push the start button.\n\n=back\n\n    flow = level * area\n\n",
        end="=cut\n",
    ),
    "ris": Records(
        "TY  - JOUR\nID  - flow{n}\nAU  - Smith, Anna\nAU  - Jones, Bob\nTI  - The flow of water in pump {n}\n"
        "JO  - Journal of Pump Stations\nPY  - 2020\nVL  - 12\nIS  - 3\nSP  - 101\nEP  - 117\nDO  - 10.1000/pump.{n}\nER  - \n\n"
    ),
    "tikiwiki": Records(
        f"! Part {{n}}\n\n{_PROSE} __Stop__ and ''wait''. See [https://example.com/{{n}}|the manual].\n\n"
        "* Open the inlet valve.\n* Push the start button.\n\n||Item|Part\nPump|P-100-{n}\nValve|V-220||\n\n"
    ),
    "tsv": Records("Pump\tP-100-{n}\t2\tDuty and standby\nValve\tV-220-{n}\t6\tBall type\nSensor\tS-31-{n}\t4\tLevel\n" * 4,
                   start="Item\tPart number\tQuantity\tNote\n"),
    "twiki": Records(
        f"---+ Part {{n}}\n\n{_PROSE} *Stop* and _wait_. See [[https://example.com/{{n}}][the manual]].\n\n"
        "   * Open the inlet valve.\n   * Push the start button.\n\n| *Item* | *Part* |\n| Pump | P-100-{n} |\n\n"
        "<verbatim>\nflow = level * area\n</verbatim>\n\n"
    ),
    "vimwiki": Records(
        f"= Part {{n}} =\n\n{_PROSE} *Stop* and _wait_. See [[https://example.com/{{n}}|the manual]].\n\n"
        "* Open the inlet valve.\n* Push the start button.\n\n| Item | Part |\n|------|------|\n| Pump | P-100-{n} |\n\n"
        "{{{\nflow = level * area\n}}}\n\n"
    ),
}


@dataclasses.dataclass(frozen=True)
class Job:
    """One conversion that each tool runs. `source` is a format and a scale, or a file name of `trigger_texts`.

    A native job runs Weavon without its compat mode.
    """

    id: str
    suite: str
    source: tuple[str, int] | str
    options: tuple[str, ...]
    scale: int = 1
    output: str = "out"
    weavon_only: bool = False
    native: bool = False


BOOK_PAIRS = (
    ("markdown", "html"), ("markdown", "docx"), ("markdown", "epub"), ("markdown", "latex"), ("markdown", "json"),
    ("gfm", "html"), ("html", "markdown"), ("html", "json"), ("latex", "html"), ("docx", "html"), ("docx", "markdown"),
    ("epub", "markdown"), ("rst", "html"), ("org", "html"), ("asciidoc", "html"), ("typst", "html"), ("ipynb", "html"),
    ("json", "html"), ("json", "json"), ("json", "latex"), ("json", "docx"), ("json", "typst"),
)
LARGE_PAIRS = (
    ("markdown", "html"), ("markdown", "json"), ("markdown", "docx"), ("html", "json"), ("latex", "json"),
    ("docx", "json"), ("json", "html"), ("json", "json"),
)


def pair_jobs(suite: str, pairs: Sequence[tuple[str, str]], scale: int) -> list[Job]:
    return [Job(f"{suite}:{a}-{b}", suite, (a, scale), ("-f", a, "-t", b), scale) for a, b in pairs]


def matrix_jobs(readers: Sequence[str], writers: Sequence[str]) -> list[Job]:
    """Each reader to JSON and each writer from JSON. Weavon also runs the middle scale, which gives the growth."""
    small, middle, large = MATRIX_SCALES
    jobs = []
    for scale in (small, middle, large):
        for name in readers:
            jobs.append(Job(f"read:{name}", "matrix", (name, scale), ("-f", name, "-t", "json"), scale,
                            weavon_only=scale == middle))
        for name in writers:
            if name not in NOT_IN_MATRIX:
                source = "references" if name in REFERENCE_FORMATS else "json"
                jobs.append(Job(f"write:{name}", "matrix", (source, scale), ("-f", "json", "-t", name), scale,
                                OUTPUT_NAMES.get(name, "out"), weavon_only=scale == middle))
    return jobs


CODE = {
    "bash": 'set -e\nfor f in *.md; do\n  echo "$f" | grep -c foo # count\ndone\n',
    "c": '#include <stdio.h>\nint main(void) { printf("%d\\n", 1); return 0; }\n',
    "cpp": "#include <vector>\nint main() { std::vector<int> v{1}; return v[0]; }\n",
    "go": 'package main\nimport "fmt"\nfunc main() { fmt.Println("x") } // print\n',
    "html": '<p class="a">text <b>x</b></p>\n',
    "java": "class A { int f(int x) { return x + 1; } } // c\n",
    "javascript": "const a = (x) => x + 1; // add\nconsole.log(`v ${a(2)}`);\n",
    "json": '{"a": [1, 2.5, true], "b": "text"}\n',
    "python": 'def add(a, b=1):\n    return a + b  # sum\nprint(f"{add(2)}")\n',
    "rust": 'fn main() {\n    let x: u32 = 5; // five\n    println!("{x}");\n}\n',
    "sql": "SELECT a, count(*) FROM t WHERE b = 'x' GROUP BY a;\n",
    "toml": '[a]\nb = "c"\nd = 1\n',
    "typescript": "const a = (x: number): number => x + 1; // add\n",
    "yaml": 'key: value\nlist:\n  - 1\n  - "two" # c\n',
}

README = """\
# Pump control{emoji}

[![build](https://example.com/build.svg)](https://example.com/build){dot}[![license](https://example.com/mit.svg)](LICENSE)

Control a pump station from the command line. It reads the level sensors, starts the pumps and writes a log.

## Install

```{shell}
curl -fsSL https://example.com/install.sh | sh
pump --version
```

## Use

| Command | Result |
|---------|--------|
| `pump start` | Start the duty pump |
| `pump stop` | Stop all pumps |

- [x] Level sensors
- [ ] Remote alarms

```{language}
use pump::Station;

fn main() {
    let station = Station::open("north"); // the station name
    println!("{}", station.level());
}
```

Read the [manual](docs/manual.md) and <https://example.com/faq> before you open an issue.
"""


def _readme(**marks: str) -> str:
    text = README
    for name, value in marks.items():
        text = text.replace("{" + name + "}", value)
    return text


@dataclasses.dataclass(frozen=True)
class Trigger:
    """A construct, and the same document without it. The difference is the cost of the first use.
    Only the document with the construct gets the `extra` options."""

    text: str
    without: str
    options: tuple[str, ...] = ("-f", "gfm", "-t", "html")
    extra: tuple[str, ...] = ()


TRIGGERS = {
    "readme": Trigger(
        _readme(emoji=" :rocket:", dot=" &middot; ", shell="bash", language="rust"),
        _readme(emoji=" (new)", dot=" - ", shell="", language=""),
    ),
    "emoji-name": Trigger("Ship it :rocket: now.\n", "Ship it (rocket) now.\n"),
    "path-with-colons": Trigger("Call `x` or tokio::io::copy now.\n", "Call `x` or tokio.io.copy now.\n"),
    "curly-quote-heading": Trigger("# It\u2019s here\n", "# It is here\n"),
    "entity": Trigger("One &middot; two\n", "One - two\n"),
    "math": Trigger("Use $Q = A v$ now.\n", "Use `Q = A v` now.\n", ("-f", "markdown", "-t", "html"), ("--mathml",)),
    "table": Trigger("| a | b |\n|---|---|\n| 1 | 2 |\n", "- a b\n- c d\n- 1 2\n"),
    "footnote": Trigger("Text[^1]\n\n[^1]: Note\n", "Text (1)\n\n(1) Note\n"),
    "template": Trigger("Text\n", "Text\n", extra=("-s", "-M", "title=T")),
    **{f"code-{name}": Trigger(f"```{name}\n{code}```\n", f"```\n{code}```\n") for name, code in CODE.items()},
}


def first_use_jobs() -> list[Job]:
    jobs = []
    for name, trigger in TRIGGERS.items():
        jobs.append(Job(f"first-use:{name}", "first-use", f"{name}.trigger", (*trigger.options, *trigger.extra)))
        jobs.append(Job(f"first-use:{name}/without", "first-use", f"{name}.without", trigger.options))
    return jobs


def trigger_texts() -> dict[str, str]:
    texts = {"empty": ""}
    for name, trigger in TRIGGERS.items():
        texts[f"{name}.trigger"] = trigger.text
        texts[f"{name}.without"] = trigger.without
    return texts


def start_jobs() -> list[Job]:
    return [
        Job("start:version", "start", "empty", ("--version",)),
        Job("start:empty-document", "start", "empty", ("-f", "markdown", "-t", "html")),
    ]


def pdf_jobs() -> list[Job]:
    """In compat mode, Weavon needs an external PDF engine as Pandoc does, so this job is native.
    Typst stops at a citation with no bibliography, so the citations are plain text."""
    options = ("-f", "markdown-citations", "-t", "pdf")
    return [Job("pdf:book", "pdf", ("markdown", PDF_SCALE), options, PDF_SCALE, "out.pdf", native=True)]


SUITES: dict[str, Callable[[Sequence[str], Sequence[str]], list[Job]]] = {
    "start": lambda readers, writers: start_jobs(),
    "first-use": lambda readers, writers: first_use_jobs(),
    "matrix": matrix_jobs,
    "book": lambda readers, writers: pair_jobs("book", BOOK_PAIRS, BOOK_SCALE),
    "large": lambda readers, writers: pair_jobs("large", LARGE_PAIRS, LARGE_SCALE),
    "pdf": lambda readers, writers: pdf_jobs(),
}


class InputError(RuntimeError):
    pass


_OOXML = "http://schemas.openxmlformats.org"
_WORKBOOK_PARTS = {
    "[Content_Types].xml": f'<Types xmlns="{_OOXML}/package/2006/content-types">'
    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
    '<Default Extension="xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
    '<Override PartName="/xl/worksheets/sheet1.xml" '
    'ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>',
    "_rels/.rels": f'<Relationships xmlns="{_OOXML}/package/2006/relationships"><Relationship Id="rId1" '
    f'Type="{_OOXML}/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>',
    "xl/workbook.xml": f'<workbook xmlns="{_OOXML}/spreadsheetml/2006/main" '
    f'xmlns:r="{_OOXML}/officeDocument/2006/relationships"><sheets><sheet name="Parts" sheetId="1" r:id="rId1"/></sheets></workbook>',
    "xl/_rels/workbook.xml.rels": f'<Relationships xmlns="{_OOXML}/package/2006/relationships"><Relationship Id="rId1" '
    f'Type="{_OOXML}/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>',
}


def workbook(path: pathlib.Path, rows: Sequence[Sequence[str]]) -> None:
    """Write one sheet of numbers and inline text. The cells must need no XML escape."""
    lines = []
    for number, row in enumerate(rows, 1):
        cells = (
            f'<c r="{chr(65 + column)}{number}"><v>{cell}</v></c>' if cell.isdigit()
            else f'<c r="{chr(65 + column)}{number}" t="inlineStr"><is><t>{cell}</t></is></c>'
            for column, cell in enumerate(row)
        )
        lines.append(f'<row r="{number}">{"".join(cells)}</row>')
    sheet = f'<worksheet xmlns="{_OOXML}/spreadsheetml/2006/main"><sheetData>{"".join(lines)}</sheetData></worksheet>'
    with zipfile.ZipFile(path, "w") as archive:
        for name, text in {**_WORKBOOK_PARTS, "xl/worksheets/sheet1.xml": sheet}.items():
            archive.writestr(zipfile.ZipInfo(name), f'<?xml version="1.0" encoding="UTF-8"?>\n{text}', zipfile.ZIP_DEFLATED)


class Inputs:
    """Writes each document one time into a folder that belongs to this code and this Pandoc version."""

    def __init__(self, work: pathlib.Path, pandoc: pathlib.Path, version: str) -> None:
        code = b"".join(pathlib.Path(name).read_bytes() for name in (__file__, make_inputs.__file__))
        self.folder = work / hashlib.sha256(code + version.encode()).hexdigest()[:16]
        self.folder.mkdir(parents=True, exist_ok=True)
        self.pandoc = pandoc

    def path(self, source: tuple[str, int] | str) -> pathlib.Path:
        name = source if isinstance(source, str) else f"{source[1]}.{source[0]}"
        path = self.folder / name
        if not path.exists():
            part = path.with_name(f"{name}.part")
            if isinstance(source, str):
                part.write_text(trigger_texts()[source], encoding="utf-8")
            else:
                self._write(*source, part)
            part.rename(path)
        return path

    def _write(self, name: str, scale: int, part: pathlib.Path) -> None:
        if name == "markdown":
            part.write_text(make_inputs.markdown(scale), encoding="utf-8")
        elif name in RECORDS:
            part.write_text(RECORDS[name].text(scale), encoding="utf-8")
        elif name == "xlsx":
            workbook(part, list(csv.reader(RECORDS["csv"].text(scale).splitlines())))
        elif name == "references":
            self._convert("bibtex", "json", scale, part)
        else:
            self._convert("markdown", name, scale, part)

    def _convert(self, reader: str, writer: str, scale: int, part: pathlib.Path) -> None:
        env = {k: v for k, v in os.environ.items() if k != "GHCRTS"} | {"SOURCE_DATE_EPOCH": INPUT_DATE}
        argv = [str(self.pandoc), "-f", reader, "-t", writer, "-s", "-M", "title=Pump station", "-o", str(part), str(self.path((reader, scale)))]
        done = subprocess.run(argv, capture_output=True, text=True, env=env, check=False)
        if done.returncode != 0 or not part.exists():
            raise InputError(f"Pandoc cannot write the input {part.stem}: {done.stderr.strip()[:300]}")
