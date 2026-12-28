"""The input files of the round-trip suite.

`files.txt` has one line for each input: a format and a source. A source is one of:

- a repository path, for example `conformance/fixtures/reader-baseline/docx-table.docx`;
- the inline input of a conformance case, `PATH.toml#CASE-ID`;
- a synthetic document, `generated:N`, that this module writes for DOCX, ODT and EPUB
  when the repository has fewer than 100 files of the format.

Run `python3 tools/roundtrip/corpus.py` to write `files.txt` again.
"""

from __future__ import annotations

import argparse
import io
import json
import random
import sys
import tomllib
import zipfile
from pathlib import Path
from typing import Literal, NamedTuple
from xml.sax.saxutils import escape, quoteattr

ROOT = Path(__file__).resolve().parents[2]
FILES = Path(__file__).resolve().parent / "files.txt"
PER_FORMAT = 100
MIN_CASE_INPUT = 80

FORMATS = {"docx": "docx", "odt": "odt", "epub": "epub", "html": "html", "latex": "tex", "markdown": "md"}
FIXTURE_GLOBS = ("conformance/fixtures/**/*", "crates/*/tests/**/*", "crates/*/fuzz/seeds/**/*")
CASE_KEYS_WITH_SIDE_INPUT = {"reader_error", "args", "files", "input_file", "cmd"}
REFUSED_FIXTURES = {"conformance/fixtures/reader-baseline/epub-external-entity.epub"}
TEX_MACRO_TESTS = "crates/weavon-tex/tests/"
HEADER = "# Written by tools/roundtrip/corpus.py. Run it to write this file again.\n"


def fixture_files(root: Path, fmt: str) -> list[str]:
    paths = {
        path.relative_to(root).as_posix()
        for pattern in FIXTURE_GLOBS
        for path in root.glob(f"{pattern}.{FORMATS[fmt]}")
        if path.is_file() and not path.name.startswith("._")
    } - REFUSED_FIXTURES
    return sorted(path for path in paths if not path.startswith(TEX_MACRO_TESTS))


def refused_cases(root: Path, case_file: Path) -> set[str]:
    relative = case_file.relative_to(root / "conformance/cases").with_suffix(".json")
    expected = root / "conformance/expected" / relative
    if not expected.is_file():
        return set()
    units = json.loads(expected.read_text(encoding="utf-8"))["units"]
    return {unit.removesuffix("#read") for unit, result in units.items() if unit.endswith("#read") and result["exit"] != 0}


def case_inputs(root: Path, fmt: str) -> list[str]:
    found: list[str] = []
    for path in sorted((root / "conformance/cases").rglob("*.toml")):
        if path.name.startswith("._"):
            continue
        data = tomllib.loads(path.read_text(encoding="utf-8"))
        refused = refused_cases(root, path)
        for case in data.get("case", []):
            text = case.get("input")
            if (
                case.get("from", data.get("from")) == fmt
                and isinstance(text, str)
                and len(text.strip()) >= MIN_CASE_INPUT
                and not CASE_KEYS_WITH_SIDE_INPUT & set(case)
                and case["id"] not in refused
            ):
                found.append(f"{path.relative_to(root).as_posix()}#{case['id']}")
    return found


def spread(items: list[str], count: int) -> list[str]:
    if len(items) <= count:
        return items
    return [items[index * len(items) // count] for index in range(count)]


def selection(root: Path = ROOT) -> list[tuple[str, str]]:
    chosen: list[tuple[str, str]] = []
    for fmt in FORMATS:
        sources = fixture_files(root, fmt)[:PER_FORMAT]
        sources += spread(case_inputs(root, fmt), PER_FORMAT - len(sources))
        sources += [f"generated:{number}" for number in range(1, PER_FORMAT - len(sources) + 1)]
        chosen += [(fmt, source) for source in sources]
    return chosen


def render(chosen: list[tuple[str, str]]) -> str:
    return HEADER + "".join(f"{fmt} {source}\n" for fmt, source in chosen)


def read_list(path: Path = FILES) -> list[tuple[str, str]]:
    chosen = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            fmt, source = line.split(maxsplit=1)
            if fmt not in FORMATS:
                raise ValueError(f"{path}: unknown format {fmt!r} in {line!r}")
            chosen.append((fmt, source))
    return chosen


def source_bytes(fmt: str, source: str, root: Path = ROOT) -> bytes:
    if source.startswith("generated:"):
        return SYNTHETIC_WRITERS[fmt](synthetic(int(source.removeprefix("generated:"))))
    path, _, case_id = source.partition("#")
    if not case_id:
        return (root / path).read_bytes()
    data = tomllib.loads((root / path).read_text(encoding="utf-8"))
    return next(case["input"] for case in data["case"] if case["id"] == case_id).encode("utf-8")


class Inline(NamedTuple):
    kind: Literal["text", "em", "strong", "link", "note"]
    text: str
    url: str = ""


class Heading(NamedTuple):
    level: int
    inlines: list[Inline]


class Para(NamedTuple):
    inlines: list[Inline]


class ItemList(NamedTuple):
    ordered: bool
    items: list[list[Inline]]


class Table(NamedTuple):
    head: list[str]
    body: list[list[str]]


Block = Heading | Para | ItemList | Table

WORDS = (
    "amber basin cedar delta ember fable grove harbor island juniper kettle lantern meadow "
    "north orbit pebble quarry river summit timber valley willow yonder canyon dune echo"
).split()


def synthetic(number: int) -> list[Block]:
    rng = random.Random(number)

    def phrase(low: int, high: int) -> str:
        return " ".join(rng.choice(WORDS) for _ in range(rng.randint(low, high)))

    def inlines() -> list[Inline]:
        pieces = [Inline("text", phrase(3, 8).capitalize())]
        for _ in range(rng.randint(1, 4)):
            kind = rng.choice(("text", "text", "em", "strong", "link", "note"))
            if kind == "link":
                pieces.append(Inline("link", phrase(1, 3), f"https://example.org/{rng.choice(WORDS)}"))
            else:
                pieces.append(Inline(kind, phrase(1, 5)))
        return pieces

    blocks: list[Block] = [Heading(1, [Inline("text", phrase(2, 4).title())])]
    for _ in range(rng.randint(4, 9)):
        kind = rng.choice(("para", "para", "heading", "bullets", "numbers", "table"))
        if kind == "heading":
            blocks.append(Heading(rng.randint(2, 3), [Inline("text", phrase(2, 4).title())]))
        elif kind in ("bullets", "numbers"):
            blocks.append(ItemList(kind == "numbers", [inlines() for _ in range(rng.randint(2, 4))]))
        elif kind == "table":
            columns = rng.randint(2, 4)
            head, *body = [[phrase(1, 2) for _ in range(columns)] for _ in range(rng.randint(2, 4))]
            blocks.append(Table(head, body))
        else:
            blocks.append(Para(inlines()))
    return blocks


def zipped(parts: list[tuple[str, str]]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        # EPUB 3.3 (section 4.3.3) and ODF 1.3 put the `mimetype` file first, with no compression.
        for name, text in sorted(parts, key=lambda part: part[0] != "mimetype"):
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_STORED if name == "mimetype" else zipfile.ZIP_DEFLATED
            archive.writestr(info, text.encode("utf-8"))
    return buffer.getvalue()


W_NS = (
    'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
    'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
)


def docx(blocks: list[Block]) -> bytes:
    links: list[str] = []
    notes: list[str] = []

    def runs(pieces: list[Inline]) -> str:
        out = []
        for index, piece in enumerate(pieces):
            gap = "" if index == 0 else '<w:r><w:t xml:space="preserve"> </w:t></w:r>'
            text = f'<w:t xml:space="preserve">{escape(piece.text)}</w:t>'
            if piece.kind == "link":
                links.append(piece.url)
                out.append(f'{gap}<w:hyperlink r:id="rIdLink{len(links)}"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr>{text}</w:r></w:hyperlink>')
            elif piece.kind == "note":
                notes.append(piece.text)
                out.append(f'<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="{len(notes)}"/></w:r>')
            else:
                props = {"em": "<w:rPr><w:i/></w:rPr>", "strong": "<w:rPr><w:b/></w:rPr>"}.get(piece.kind, "")
                out.append(f"{gap}<w:r>{props}{text}</w:r>")
        return "".join(out)

    body = []
    for block in blocks:
        match block:
            case Heading(level, inlines):
                body.append(f'<w:p><w:pPr><w:pStyle w:val="Heading{level}"/></w:pPr>{runs(inlines)}</w:p>')
            case Para(inlines):
                body.append(f"<w:p>{runs(inlines)}</w:p>")
            case ItemList(ordered, items):
                props = f'<w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{2 if ordered else 1}"/></w:numPr></w:pPr>'
                body += [f"<w:p>{props}{runs(item)}</w:p>" for item in items]
            case Table(head, rows):
                grid = "".join('<w:gridCol w:w="2000"/>' for _ in head)
                cells = "".join(
                    "<w:tr>" + "".join(f"<w:tc><w:p>{runs([Inline('text', cell)])}</w:p></w:tc>" for cell in row) + "</w:tr>"
                    for row in [head, *rows]
                )
                body.append(f'<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{cells}</w:tbl><w:p/>')
    document = f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n<w:document {W_NS}><w:body>{"".join(body)}</w:body></w:document>'
    footnotes = "".join(
        f'<w:footnote w:id="{index}"><w:p><w:r><w:t xml:space="preserve">{escape(text)}</w:t></w:r></w:p></w:footnote>'
        for index, text in enumerate(notes, 1)
    )
    heading_styles = "".join(
        f'<w:style w:type="paragraph" w:styleId="Heading{level}"><w:name w:val="heading {level}"/><w:basedOn w:val="Normal"/>'
        f'<w:pPr><w:outlineLvl w:val="{level - 1}"/></w:pPr></w:style>'
        for level in (1, 2, 3)
    )
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    link_rels = "".join(
        f'<Relationship Id="rIdLink{index}" Type="{rel}/hyperlink" Target={quoteattr(url)} TargetMode="External"/>'
        for index, url in enumerate(links, 1)
    )
    part = "application/vnd.openxmlformats-officedocument.wordprocessingml"
    return zipped([
        ("[Content_Types].xml",
         '<?xml version="1.0" encoding="UTF-8"?>\n<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
         '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
         '<Default Extension="xml" ContentType="application/xml"/>'
         f'<Override PartName="/word/document.xml" ContentType="{part}.document.main+xml"/>'
         f'<Override PartName="/word/styles.xml" ContentType="{part}.styles+xml"/>'
         f'<Override PartName="/word/numbering.xml" ContentType="{part}.numbering+xml"/>'
         f'<Override PartName="/word/footnotes.xml" ContentType="{part}.footnotes+xml"/></Types>'),
        ("_rels/.rels",
         '<?xml version="1.0" encoding="UTF-8"?>\n<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
         f'<Relationship Id="rId1" Type="{rel}/officeDocument" Target="word/document.xml"/></Relationships>'),
        ("word/_rels/document.xml.rels",
         '<?xml version="1.0" encoding="UTF-8"?>\n<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
         f'<Relationship Id="rId1" Type="{rel}/styles" Target="styles.xml"/>'
         f'<Relationship Id="rId2" Type="{rel}/numbering" Target="numbering.xml"/>'
         f'<Relationship Id="rId3" Type="{rel}/footnotes" Target="footnotes.xml"/>{link_rels}</Relationships>'),
        ("word/document.xml", document),
        ("word/styles.xml",
         f'<?xml version="1.0" encoding="UTF-8"?>\n<w:styles {W_NS}>'
         '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>'
         f'{heading_styles}<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/></w:style>'
         '<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/></w:style>'
         '<w:style w:type="character" w:styleId="FootnoteReference"><w:name w:val="footnote reference"/>'
         '<w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style></w:styles>'),
        ("word/numbering.xml",
         f'<?xml version="1.0" encoding="UTF-8"?>\n<w:numbering {W_NS}>'
         '<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="*"/></w:lvl></w:abstractNum>'
         '<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>'
         '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>'),
        ("word/footnotes.xml",
         f'<?xml version="1.0" encoding="UTF-8"?>\n<w:footnotes {W_NS}>'
         '<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>'
         f'<w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>{footnotes}</w:footnotes>'),
    ])


ODF_NS = (
    'xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
    'xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" '
    'xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" '
    'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" '
    'xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" '
    'xmlns:xlink="http://www.w3.org/1999/xlink" office:version="1.3"'
)


def odt(blocks: list[Block]) -> bytes:
    note_count = 0

    def spans(pieces: list[Inline]) -> str:
        nonlocal note_count
        out = []
        for index, piece in enumerate(pieces):
            gap = "" if index == 0 or piece.kind == "note" else " "
            text = escape(piece.text)
            if piece.kind == "link":
                out.append(f'{gap}<text:a xlink:type="simple" xlink:href={quoteattr(piece.url)}>{text}</text:a>')
            elif piece.kind == "note":
                note_count += 1
                out.append(
                    f'<text:note text:id="ftn{note_count}" text:note-class="footnote"><text:note-citation>{note_count}</text:note-citation>'
                    f"<text:note-body><text:p>{text}</text:p></text:note-body></text:note>"
                )
            elif piece.kind in ("em", "strong"):
                out.append(f'{gap}<text:span text:style-name="{"T1" if piece.kind == "em" else "T2"}">{text}</text:span>')
            else:
                out.append(f"{gap}{text}")
        return "".join(out)

    def row(cells: list[str]) -> str:
        return "<table:table-row>" + "".join(
            f'<table:table-cell office:value-type="string"><text:p>{escape(cell)}</text:p></table:table-cell>' for cell in cells
        ) + "</table:table-row>"

    body = []
    for number, block in enumerate(blocks, 1):
        match block:
            case Heading(level, inlines):
                body.append(f'<text:h text:outline-level="{level}">{spans(inlines)}</text:h>')
            case Para(inlines):
                body.append(f"<text:p>{spans(inlines)}</text:p>")
            case ItemList(ordered, items):
                entries = "".join(f"<text:list-item><text:p>{spans(item)}</text:p></text:list-item>" for item in items)
                body.append(f'<text:list text:style-name="{"L2" if ordered else "L1"}">{entries}</text:list>')
            case Table(head, rows):
                body.append(
                    f'<table:table table:name="Table{number}"><table:table-column table:number-columns-repeated="{len(head)}"/>'
                    f'<table:table-header-rows>{row(head)}</table:table-header-rows>{"".join(row(cells) for cells in rows)}</table:table>'
                )
    content = (
        f'<?xml version="1.0" encoding="UTF-8"?>\n<office:document-content {ODF_NS}><office:automatic-styles>'
        '<style:style style:name="T1" style:family="text"><style:text-properties fo:font-style="italic"/></style:style>'
        '<style:style style:name="T2" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>'
        '<text:list-style style:name="L1"><text:list-level-style-bullet text:level="1" text:bullet-char="*"/></text:list-style>'
        '<text:list-style style:name="L2"><text:list-level-style-number text:level="1" style:num-format="1" style:num-suffix="."/></text:list-style>'
        f'</office:automatic-styles><office:body><office:text>{"".join(body)}</office:text></office:body></office:document-content>'
    )
    mime = "application/vnd.oasis.opendocument.text"
    return zipped([
        ("mimetype", mime),
        ("META-INF/manifest.xml",
         '<?xml version="1.0" encoding="UTF-8"?>\n<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">'
         f'<manifest:file-entry manifest:full-path="/" manifest:media-type="{mime}"/>'
         '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>'
         '<manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/></manifest:manifest>'),
        ("content.xml", content),
        ("styles.xml", f'<?xml version="1.0" encoding="UTF-8"?>\n<office:document-styles {ODF_NS}><office:styles/></office:document-styles>'),
    ])


def xhtml_body(blocks: list[Block]) -> str:
    notes: list[str] = []

    def inline(pieces: list[Inline]) -> str:
        out = []
        for index, piece in enumerate(pieces):
            gap = "" if index == 0 or piece.kind == "note" else " "
            text = escape(piece.text)
            if piece.kind == "link":
                out.append(f"{gap}<a href={quoteattr(piece.url)}>{text}</a>")
            elif piece.kind == "note":
                notes.append(text)
                number = len(notes)
                out.append(f'<a epub:type="noteref" href="#fn{number}" id="fnref{number}">{number}</a>')
            elif piece.kind in ("em", "strong"):
                out.append(f"{gap}<{piece.kind}>{text}</{piece.kind}>")
            else:
                out.append(f"{gap}{text}")
        return "".join(out)

    body = []
    for block in blocks:
        match block:
            case Heading(level, inlines):
                body.append(f"<h{level}>{inline(inlines)}</h{level}>")
            case Para(inlines):
                body.append(f"<p>{inline(inlines)}</p>")
            case ItemList(ordered, items):
                tag = "ol" if ordered else "ul"
                body.append(f"<{tag}>" + "".join(f"<li>{inline(item)}</li>" for item in items) + f"</{tag}>")
            case Table(head, rows):
                cells = "".join(f"<th>{escape(cell)}</th>" for cell in head)
                body_rows = "".join("<tr>" + "".join(f"<td>{escape(cell)}</td>" for cell in row) + "</tr>" for row in rows)
                body.append(f"<table><thead><tr>{cells}</tr></thead><tbody>{body_rows}</tbody></table>")
    body += [f'<aside epub:type="footnote" id="fn{number}"><p>{text}</p></aside>' for number, text in enumerate(notes, 1)]
    return "\n".join(body)


def epub(blocks: list[Block]) -> bytes:
    title = escape(blocks[0].inlines[0].text)
    xhtml = (
        '<?xml version="1.0" encoding="UTF-8"?>\n<html xmlns="http://www.w3.org/1999/xhtml" '
        'xmlns:epub="http://www.idpf.org/2007/ops" lang="en" xml:lang="en"><head><title>{title}</title></head><body>{body}</body></html>'
    )
    nav = '<nav epub:type="toc" id="toc"><ol><li><a href="chapter.xhtml">' + title + "</a></li></ol></nav>"
    return zipped([
        ("mimetype", "application/epub+zip"),
        ("META-INF/container.xml",
         '<?xml version="1.0" encoding="UTF-8"?>\n<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
         '<rootfiles><rootfile full-path="EPUB/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'),
        ("EPUB/content.opf",
         '<?xml version="1.0" encoding="UTF-8"?>\n<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">'
         '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
         f'<dc:identifier id="uid">urn:weavon:roundtrip:{title.replace(" ", "-").lower()}</dc:identifier><dc:title>{title}</dc:title>'
         '<dc:language>en</dc:language><meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata>'
         '<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>'
         '<item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/></manifest>'
         '<spine><itemref idref="chapter"/></spine></package>'),
        ("EPUB/nav.xhtml", xhtml.format(title=title, body=nav)),
        ("EPUB/chapter.xhtml", xhtml.format(title=title, body=xhtml_body(blocks))),
    ])


SYNTHETIC_WRITERS = {"docx": docx, "odt": odt, "epub": epub}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.parse_args(argv)
    chosen = selection()
    FILES.write_text(render(chosen), encoding="utf-8")
    counts = {fmt: sum(1 for f, source in chosen if f == fmt and not source.startswith("generated:")) for fmt in FORMATS}
    print("corpus: wrote tools/roundtrip/files.txt; repository inputs: " + ", ".join(f"{fmt} {n}" for fmt, n in counts.items()))
    return 0


if __name__ == "__main__":
    sys.exit(main())
