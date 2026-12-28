#!/usr/bin/env python3
"""Compares the accessibility check with Ace by DAISY.

The tool writes one book for each case, runs `check_accessibility` and Ace on
it, and compares the rules that both programs have. A case agrees when both
programs find the same rules. The exit code is 0 when each case agrees.

    cargo build -p weavon-epub --example check_accessibility
    python3 crates/weavon-epub/tools/ace_agreement.py \\
        --check target/debug/examples/check_accessibility \\
        --ace node_modules/.bin/ace-puppeteer [BOOK.epub ...]
"""

import argparse
import json
import pathlib
import subprocess
import sys
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor

RULES = {
    "metadata-accessmode": "access-mode",
    "metadata-accessmodesufficient": "access-mode-sufficient",
    "metadata-accessibilityfeature": "accessibility-feature",
    "metadata-accessibilityhazard": "accessibility-hazard",
    "metadata-accessibilitysummary": "accessibility-summary",
    "metadata-accessmode-invalid": "metadata-value",
    "metadata-accessmodesufficient-invalid": "metadata-value",
    "metadata-accessibilityfeature-invalid": "metadata-value",
    "metadata-accessibilityhazard-invalid": "metadata-value",
    "epub-title": "publication-title",
    "epub-lang": "metadata-language",
    "epub-pagesource": "page-source",
    "epub-pagelist-missing-pagebreak": "page-list",
    "epub-type-has-matching-role": "structure-role",
    "pagebreak-label": "page-break-label",
    "document-title": "page-title",
    "html-has-lang": "page-language",
    "html-lang-valid": "page-language",
    "html-xml-lang-mismatch": "page-language",
    "valid-lang": "part-language",
    "image-alt": "image-alt",
    "input-image-alt": "image-alt",
    "area-alt": "image-alt",
    "role-img-alt": "image-alt",
    "svg-img-alt": "image-alt",
    "heading-order": "heading-order",
    "empty-heading": "empty-heading",
    "scope-attr-valid": "header-scope",
    "link-name": "link-text",
    "label": "form-label",
    "select-name": "form-label",
    "color-contrast": "color-contrast",
}

CONTAINER = (
    '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
    '<rootfiles><rootfile full-path="EPUB/content.opf" '
    'media-type="application/oebps-package+xml"/></rootfiles></container>'
)
PACKAGE = """<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id" xml:lang="en">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="id">urn:uuid:6a1c1b2a-8d0f-4c58-9c5a-0d3a5a1f7f10</dc:identifier>
<dc:title>Book</dc:title>
<dc:language>en</dc:language>
<meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
<meta property="schema:accessMode">textual</meta>
<meta property="schema:accessModeSufficient">textual</meta>
<meta property="schema:accessibilityFeature">tableOfContents</meta>
<meta property="schema:accessibilityHazard">none</meta>
<meta property="schema:accessibilitySummary">The book has text only.</meta>
</metadata>
<manifest>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="one" href="one.xhtml" media-type="application/xhtml+xml"/>
<item id="pic" href="pic.svg" media-type="image/svg+xml"/>
</manifest>
<spine><itemref idref="one"/></spine>
</package>"""
PAGE = """<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="en" xml:lang="en">
<head><title>One</title></head><body>BODY</body></html>"""
NAV = PAGE.replace(
    "BODY",
    '<nav epub:type="toc" role="doc-toc"><h1>Contents</h1><ol><li><a href="one.xhtml">One</a>'
    "</li></ol></nav>"
)
PAGE_BREAK = '<span epub:type="pagebreak" role="doc-pagebreak" id="p1" aria-label="1"></span>'
PICTURE = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><path d="M0 0h1v1z"/></svg>'


def body(html):
    return {"one.xhtml": PAGE.replace("BODY", f"<h1>One</h1><p>Text.</p>{html}")}


def package(old, new=""):
    assert old in PACKAGE, old
    return {"content.opf": PACKAGE.replace(old, new)}


def page(old, new):
    text = PAGE.replace("BODY", "<h1>One</h1><p>Text.</p>")
    assert old in text, old
    return {"one.xhtml": text.replace(old, new)}


def pages(page_break, *, listed=True, source=True):
    files = body(f"<p>{page_break}x</p>")
    if listed:
        page_list = (
            '<nav epub:type="page-list" role="doc-pagelist"><ol><li><a href="one.xhtml#p1">1</a>'
            "</li></ol></nav></body>"
        )
        files["nav.xhtml"] = NAV.replace("</body>", page_list)
    if source:
        name = '<meta property="pageBreakSource">urn:isbn:9780000000002</meta>\n</metadata>'
        files |= package("</metadata>", name)
    return files


def meta(name, value):
    return f'<meta property="schema:{name}">{value}</meta>\n'


CASES = {
    "complete": {},
    "good-content": body(
        '<h2>Two</h2><p><img src="pic.svg" alt="A box"/><img src="pic.svg" alt=""/>'
        '<img src="pic.svg" role="presentation"/><span lang="fr" xml:lang="fr">un</span>'
        '<a href="one.xhtml"><img src="pic.svg" alt="The start"/></a></p>'
        '<p><label><input type="checkbox"/>Done</label></p>'
        '<table><tr><th scope="col">A</th><th scope="col">B</th></tr>'
        "<tr><td>x</td><td>y</td></tr></table>"
        '<section epub:type="chapter" role="doc-chapter" aria-label="C"><p>x</p></section>'
    ),
    "no-access-mode": package(meta("accessMode", "textual")),
    "no-feature": package(meta("accessibilityFeature", "tableOfContents")),
    "no-hazard": package(meta("accessibilityHazard", "none")),
    "no-sufficient": package(meta("accessModeSufficient", "textual")),
    "no-summary": package(meta("accessibilitySummary", "The book has text only.")),
    "unknown-mode": package('accessMode">textual', 'accessMode">text'),
    "unknown-feature": package(">tableOfContents<", ">toc<"),
    "unknown-hazard": package(">none<", ">danger<"),
    "no-metadata-language": package(' xml:lang="en"'),
    "no-title": package("<dc:title>Book</dc:title>\n"),
    "no-page-title": page("<title>One</title>", "<title></title>"),
    "no-page-language": page(' lang="en" xml:lang="en"', ""),
    "xml-language-only": page(' lang="en" xml:lang="en"', ' xml:lang="en"'),
    "other-xml-language": page('xml:lang="en"', 'xml:lang="fr"'),
    "bad-page-language": page(' lang="en" xml:lang="en"', ' lang="english1" xml:lang="english1"'),
    "bad-part-language": body('<p lang="f">Un</p>'),
    "image-without-alt": body('<p><img src="pic.svg"/></p>'),
    "image-with-blank-alt": body('<p><img src="pic.svg" alt=" "/></p>'),
    "image-with-title": body('<p><img src="pic.svg" title="A box"/></p>'),
    "drawing-without-name": body(
        '<svg xmlns="http://www.w3.org/2000/svg" role="img"><path d="M0 0h1"/></svg>'
        '<p><span role="img">x</span></p>'
    ),
    "drawing-with-name": body(
        '<svg xmlns="http://www.w3.org/2000/svg" role="img"><title>A line</title></svg>'
    ),
    "skipped-heading": body("<h3>Deep</h3>"),
    "empty-heading": body("<h2> </h2>"),
    "bad-scope": body(
        '<table><tr><th scope="column">A</th><th scope="col">B</th></tr>'
        "<tr><td>x</td><td>y</td></tr></table>"
    ),
    "cell-scope": body(
        '<table><tr><th scope="col">A</th><th scope="col">B</th></tr>'
        '<tr><td scope="row">x</td><td>y</td></tr></table>'
    ),
    "link-without-text": body('<p><a href="one.xhtml"><b> </b></a></p>'),
    "link-with-title": body('<p><a href="one.xhtml" title="Start"></a></p>'),
    "link-of-empty-alt": body('<p><a href="one.xhtml"><img src="pic.svg" alt=""/></a></p>'),
    "page-break": pages(PAGE_BREAK),
    "page-break-without-list": pages(PAGE_BREAK, listed=False),
    "page-list-without-source": pages(PAGE_BREAK, source=False),
    "page-break-without-label": pages(PAGE_BREAK.replace(' aria-label="1"', "")),
    "types-without-role": body(
        "".join(
            f'<section epub:type="{name}"><p>x</p></section>'
            for name in ["chapter", "bodymatter", "appendix"]
        )
    ),
    "body-without-role": page("<body>", '<body epub:type="chapter">'),
    "types-of-html": body(
        '<figure epub:type="figure"><p>x</p></figure><ul epub:type="list">'
        '<li epub:type="list-item">x</li></ul><dl><dt epub:type="glossterm">x</dt>'
        '<dd epub:type="glossdef">y</dd></dl>'
    ),
    "types-on-other-elements": body(
        '<div epub:type="list"><p epub:type="list-item">x</p></div>'
        '<p><b epub:type="glossterm">x</b></p>'
    ),
    "types-without-equal-role": body(
        '<section epub:type="bodymatter"><p>x</p></section>'
        '<section epub:type="titlepage"><p>x</p></section>'
    ),
    "hidden-problems": body(
        '<div aria-hidden="true"><img src="pic.svg"/></div><div hidden="hidden"><h5>x</h5></div>'
    ),
    "input-without-label": body('<p><input type="text"/> Name</p>'),
    "input-with-label": body('<p><label for="i">N</label><input id="i"/></p>'),
    "input-in-label": body("<p><label>N <input/></label></p>"),
    "select-without-label": body("<p><select><option>One</option></select></p>"),
    "contrast-low": body('<p style="color:#777;background-color:#fff">Some words</p>'),
    "contrast-limit": body('<p style="color:#767676;background-color:#fff">Some words</p>'),
}


def write_book(path, files):
    with zipfile.ZipFile(path, "w") as book:
        book.writestr("mimetype", "application/epub+zip")
        book.writestr("META-INF/container.xml", CONTAINER)
        parts = {"content.opf": PACKAGE, "nav.xhtml": NAV, "pic.svg": PICTURE} | body("") | files
        for name, text in parts.items():
            book.writestr(f"EPUB/{name}", text)


def ace_rules(ace, book, out):
    subprocess.run(
        [ace, "-f", "-s", "-o", out, book], capture_output=True, timeout=300, check=False
    )
    report = json.loads((out / "report.json").read_text())
    found = {
        result["earl:test"]["dct:title"]
        for part in report["assertions"]
        for result in part.get("assertions", [])
    }
    return {RULES[rule] for rule in found if rule in RULES}, found - RULES.keys()


def weavon_rules(check, book):
    lines = subprocess.run(
        [check, book], capture_output=True, timeout=60, check=True, text=True
    ).stdout.splitlines()
    found = {line.split("\t")[2].removeprefix("epub-a11y-") for line in lines[:-1]}
    return found & set(RULES.values()), found - set(RULES.values())


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--check", required=True, help="the check_accessibility program")
    parser.add_argument("--ace", required=True, help="the ace-puppeteer program")
    parser.add_argument("books", nargs="*", type=pathlib.Path, help="more books to compare")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        books = list(options.books)
        for name, files in CASES.items():
            books.append(folder / f"{name}.epub")
            write_book(books[-1], files)

        def compare(numbered):
            number, book = numbered
            ace, only_ace = ace_rules(options.ace, book, folder / f"ace-{number}")
            weavon, only_weavon = weavon_rules(options.check, book)
            return book.stem, ace, weavon, only_ace, only_weavon

        different = 0
        with ThreadPoolExecutor(4) as pool:
            for name, ace, weavon, only_ace, only_weavon in pool.map(compare, enumerate(books)):
                different += ace != weavon
                print("agree " if ace == weavon else "DIFFER", name, *sorted(ace & weavon))
                for label, rules in [
                    ("only Ace", ace - weavon),
                    ("only Weavon", weavon - ace),
                    ("no equal rule in Weavon", only_ace),
                    ("no equal rule in Ace", only_weavon),
                ]:
                    if rules:
                        print(f"    {label}:", *sorted(rules))
    print(f"ace_agreement: {len(books)} books, {different} differ")
    return 1 if different else 0


if __name__ == "__main__":
    sys.exit(main())
