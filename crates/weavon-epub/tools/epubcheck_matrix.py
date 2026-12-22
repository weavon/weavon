#!/usr/bin/env python3
"""Writes a matrix of EPUB 2 and EPUB 3 books and validates each with EPUBCheck.

Usage:
    epubcheck_matrix.py --weavon PROGRAM --epubcheck epubcheck.jar [--java java]
                        [--compat] [--only NAME] [--keep DIR]

The exit code is 0 when no book has a FATAL, ERROR or WARNING message, 1 when
one has, and 2 when the tool cannot run. `--compat` writes the books with
`--compat=pandoc`. Those books can have messages, because they equal the books
of Pandoc.
"""

import argparse
import base64
import json
import os
import struct
import subprocess
import sys
import tempfile
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def png(width=4, height=3):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    rows = (b"\0" + b"\x30\x60\x90" * width) * height
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


SVG = (
    '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10" '
    'viewBox="0 0 20 10"><title>Bar</title><rect width="20" height="10"/></svg>'
)

FILES = {
    "pic.png": png(),
    "two words.png": png(5, 5),
    "cover.png": png(60, 80),
    "bar.svg": SVG.encode(),
    "book.css": b"body { font-family: serif; }\nh1 { color: #123456; }\n",
    "film.mp4": b"\0\0\0\x18ftypmp42",
    "tone.mp3": b"ID3\3\0\0\0\0\0\0",
    "face.ttf": b"\0\1\0\0" + bytes(60),
    "urls.css": b'@import "other.css";\nbody { background: url(pic.png); }\n',
    "dot.bmp": b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\1\0\0\0\1\0\0\0\1\0\x18\0" + bytes(28),
    "page.pdf": b"%PDF-1.4\n%%EOF\n",
    "move.gif": b"GIF89a\1\0\1\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\4\1\0\0\0\0,\0\0\0\0\1\0\1\0\0\2\2D\1\0;",
    "2 Face.otf": b"OTTO" + bytes(60),
    "fonts.css": (
        b"@import url(book.css) screen;\n/* url(no.png) */\n@font-face { font-family: F; "
        b"src: url('../fonts/face.ttf'); }\n@font-face { font-family: G; src: url(face.ttf?v=2#x) }\n"
        b"p { background: URL( \"gone.png\" ); content: 'url(a)'; }\n"
    ),
    "page.html": (
        b'<?xml version="1.0" encoding="UTF-8"?>\n'
        b'<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">\n'
        b"<head><title>$pagetitle$</title></head>\n<body>$body$$if(titlepage)$<h1>$title$</h1>$endif$</body>\n</html>\n"
    ),
    "extra.xml": (
        b'<dc:publisher>Weavon Press</dc:publisher>\n<dc:rights>CC0</dc:rights>\n'
        b'<dc:creator opf:role="ill" opf:file-as="Doe, Jane">Jane Doe</dc:creator>\n'
    ),
}

HEAD = "---\ntitle: {}\nauthor: Ada Writer\nlang: {}\n---\n\n"


def book(body, title="Test book", lang="en"):
    return HEAD.format(title, lang) + body


# name -> (source, extra arguments)
CASES = {
    "headings-toc": (
        book("# One\n\nText.\n\n## One A\n\n### Deep\n\nText.\n\n# Two\n\n## Two A\n\nText.\n"),
        ["--toc", "--toc-depth=3"],
    ),
    "number-sections": (
        book("# One\n\n## Sub\n\n# Two {-}\n\n# Three {.unlisted .unnumbered}\n\nText.\n"),
        ["--toc", "-N", "--split-level=2"],
    ),
    "skipped-levels": (
        book("### Deep first\n\nText.\n\n# Top\n\n#### Skip\n\nText.\n\n## Mid\n"),
        ["--toc", "--toc-depth=6"],
    ),
    "images": (
        book(
            "# Images\n\nAn ![inline](pic.png) image and ![](pic.png).\n\n"
            "![A caption](pic.png){#fig:a width=4cm}\n\n"
            "![](pic.png){alt=\"Described\" width=2in height=30px}\n\n"
            "![Spaces](<two words.png>)\n"
        ),
        [],
    ),
    "tables": (
        book(
            "# Tables\n\n| A | B |\n|:--|--:|\n| 1 | 2 |\n\n: Caption {#tbl:one}\n\n"
            "+-----+-----+\n| A   | B   |\n+=====+:===:+\n| - x | y   |\n|     |     |\n"
            "|     | z   |\n+-----+-----+\n| wide      |\n+-----+-----+\n\n"
            "-------  ------\n1        2\n3        4\n-------  ------\n\n"
            "----------- -----------\n First       Second\n----------- -----------\n"
            " long text   more text\n and more    here\n----------- -----------\n"
        ),
        [],
    ),
    "footnotes": (
        book(
            "# Notes\n\nClaim[^1] and inline^[An *inline* note.].\n\n"
            "[^1]: First.\n\n    Second paragraph.\n\n    ``` c\n    int x;\n    ```\n\n"
            "# Next\n\nMore[^2].\n\n[^2]: Again.\n"
        ),
        ["--toc"],
    ),
    "math-default": (
        book("# Math $x^2$\n\nInline $a_1 + \\frac{b}{c}$ and\n\n$$\\sum_{i=0}^n i^2$$\n"),
        ["--toc"],
    ),
    "math-mathml": (
        book(
            "# Math\n\n$\\sqrt{x}$\n\n$$\\begin{pmatrix}1 & 2\\\\3 & 4\\end{pmatrix}$$\n\n"
            "$$\\begin{aligned}a&=b\\\\c&=d\\end{aligned}$$\n\n$\\mathbb{R}\\ \\text{for all}$\n"
        ),
        ["--mathml"],
    ),
    "svg": (
        book("# SVG\n\n![Bar](bar.svg)\n\n![Inline bar](bar.svg){width=1in} text\n\n"
             "```{=html}\n" + SVG + "\n```\n"),
        [],
    ),
    "code": (
        book(
            "# Code\n\n``` python\ndef f(x):\n    return x < 1 & 2\n```\n\n"
            "``` {.c .numberLines startFrom=\"10\" #snippet}\nint main(void) { return 0; }\n```\n\n"
            "`inline`{.haskell} and `<raw>`\n\n    indented\n"
        ),
        [],
    ),
    "rtl-arabic": (
        "---\ntitle: كتاب\nlang: ar\ndir: rtl\npage-progression-direction: rtl\n---\n\n"
        "# الفصل الأول\n\nنص عربي مع [English]{lang=en dir=ltr}.\n",
        ["--toc"],
    ),
    "cjk": (
        "---\ntitle: 日本語の本\nauthor: 山田太郎\nlang: ja\n---\n\n"
        "# 第一章\n\n本文です。\n\n# 第二章 {#二}\n\n[参照](#二)\n",
        ["--toc"],
    ),
    "cover": (book("# One\n\nText.\n"), ["--epub-cover-image=cover.png", "--toc"]),
    "svg-cover": (book("# One\n\nText.\n"), ["--epub-cover-image=bar.svg"]),
    "chapters": (
        book(
            "# One {#one}\n\nSee [two](#two), [sub](#sub) and [web](https://example.com/a?b=c&d=e).\n\n"
            "# Two {#two}\n\n## Sub {#sub}\n\nBack to [one](#one).\n\n# Three\n\nText.\n"
        ),
        ["--toc", "--split-level=2"],
    ),
    "custom-css": (book("# One\n\n::: {.box}\nText.\n:::\n"), ["--css=book.css"]),
    "metadata": (
        "---\ntitle:\n- type: main\n  text: Main & title\n- type: subtitle\n  text: Sub\n"
        "creator:\n- role: author\n  text: Ann A\n  file-as: A, Ann\n- role: editor\n  text: Ed E\n"
        "contributor: Con T\nidentifier:\n- scheme: ISBN-13\n  text: 978-3-16-148410-0\n"
        "date: 2024-05-06\nsubject: [Tests, Books]\ndescription: A <book> & more\n"
        "publisher: P\nrights: CC0\nbelongs-to-collection: Series\ngroup-position: 2\n"
        "lang: en-GB\nibooks:\n  version: 1.3.4\n---\n\n# One\n\nText.\n",
        ["--epub-metadata=extra.xml"],
    ),
    "lists": (
        book(
            "# Lists\n\n- [ ] open\n- [x] done\n\n(iv) four\n(v) five\n\n3. three\n\n    a. nested\n\n"
            "Term\n:   Definition\n\n:   Second\n\n(@ex) Example\n\nSee (@ex).\n\n| line\n|   block\n"
        ),
        [],
    ),
    "inline-styles": (
        book(
            "# Styles\n\n*e* **s** ~~d~~ [sc]{.smallcaps} [u]{.underline} [m]{.mark} H~2~O x^2^ "
            "\"quoted\" 'single' line\\\nbreak a---b\n\n> Quote\n\n---\n\n"
            "[span]{#s key=val data-x=y style=\"color: red\" title=T}\n\n"
            "::: {#d .warning role=note aria-label=Note}\nText.\n:::\n"
        ),
        [],
    ),
    "raw-html": (
        book(
            "# Raw\n\n<details><summary>More</summary>\n\nHidden.\n\n</details>\n\n"
            "Line<br>break <kbd>Ctrl</kbd> <img src=\"pic.png\" alt=\"raw\"> <abbr title=\"x\">y</abbr>\n\n"
            "<hr>\n\n<!-- a comment -- here -->\n\n&nbsp;entity&copy;\n"
        ),
        [],
    ),
    "identifiers": (
        book(
            "# Same\n\nA\n\n# Same\n\nB\n\n# 2024 {#2024}\n\n[a]{#x}\n\n[b]{#1x}\n\n"
            "[l1](#2024) [l2](#1x)\n\n## Dots. and (parens)\n"
        ),
        ["--toc"],
    ),
    "id-prefix": (
        book("# One\n\nText[^1] [l](#two).\n\n[^1]: N.\n\n# Two {#two}\n"),
        ["--id-prefix=p-", "--toc"],
    ),
    "links": (
        book(
            "# Links\n\n<mail@example.com> <https://example.com/ü?q=a b>\n\n"
            "[space](<https://example.com/a b>) [rel](other.html) [gone](#nowhere) [empty]()\n"
            "[port](https://example.com:8080/x) [ftp](ftp://example.com/x)\n"
        ),
        [],
    ),
    "minimal": ("Only text.\n", []),
    "empty": ("", []),
    "abstract": (
        "---\ntitle: T *e*\nsubtitle: S\nauthor: [A, B]\ndate: 2020\nabstract: |\n  One.\n\n  Two.\n"
        "lang: de-DE\n---\n\n# Eins\n\nText.\n",
        ["--toc", "--top-level-division=chapter"],
    ),
    "no-title-page": (book("Lead.\n\n# One\n\nText.\n"), ["--epub-title-page=false"]),
    "epub-types": (
        book(
            "# Preface {epub:type=preface}\n\nText.\n\n# Body\n\nText.\n\n"
            "# Appendix {epub:type=appendix}\n\nText.\n"
        ),
        ["--toc"],
    ),
    "figures": (
        book(
            "# Figures\n\n::: {#fig}\n![one](pic.png)\n\n![two](pic.png)\n:::\n\n"
            "[![linked](pic.png)](https://example.com)\n\n"
            "![data](data:image/png;base64," + base64.b64encode(png()).decode() + ")\n"
        ),
        [],
    ),
    "headings-rich": (
        book(
            "# A `code` & <b>[link](https://example.com)</b>^[note]\n\nText.\n\n"
            "# ![icon](pic.png) Image\n\nText.\n\n# $x$\n\nText.\n"
        ),
        ["--toc"],
    ),
    "missing-image": (book("# One\n\nBefore ![A chart](gone.png) after.\n\n![Figure](gone.png)\n"), []),
    "media": (
        book(
            "# Media\n\n![A film](film.mp4)\n\n![](tone.mp3)\n\n"
            "```{=html}\n<video controls src=\"film.mp4\"><p>Text.</p></video>\n```\n"
        ),
        [],
    ),
    "table-spans": (
        book(
            "# T\n\n```{=html}\n<p>x</p>\n```\n\n+---+---+---+\n| A     | B |\n+===+===+===+\n"
            "| 1 | 2 | 3 |\n|   +---+---+\n|   | 4 | 5 |\n+===+===+===+\n| f | g | h |\n+===+===+===+\n"
        ),
        [],
    ),
    "attributes": (
        book(
            "# H {.c lang=fr key=v}\n\n[a b]{#a:b .x lang=fr dataset=1 Data-Up=2 xml:lang=de}\n\n"
            "::: {#sp:ace key=\"a & b\" wide=1 .d}\nText [l](#a:b).\n:::\n\n"
            "![x](pic.png){#i:mg .q key=z loading=lazy}\n\n[k](https://e.org){target=_blank rel=nofollow key=1}\n\n"
            "`c`{#c:1 key=2}\n\n[one]{#same} [two]{#same} [see](#same)\n"
        ),
        ["--toc"],
    ),
    "unbalanced-raw": (
        book(
            "# Raw\n\n```{=html}\n<div><p>One<p>Two<ul><li>a<li>b</ul>\n```\n\nAfter.\n\n"
            "```{=html}\n<input type=checkbox checked disabled> <video controls></video></section>\n```\n"
        ),
        [],
    ),
    "raw-split": (
        book("# R\n\n<div class=\"a\">\n\nInside *it*.\n\n</div>\n\na <b>b `c`</b> &lt; d\n"),
        ["-f", "markdown-native_divs-native_spans"],
    ),
    "bad-language": ("---\ntitle: T\nlang: english_UK!\n---\n\n# One\n\n[x]{lang=\"??\"}\n", []),
    "odd-metadata": (
        "---\ntitle: ''\nauthor: ''\ncreator:\n- role: baker\n  text: B\ndate: sometime\nidentifier: ''\n"
        "subject: ''\nrights: ''\nlang: en\nbelongs-to-collection:\n- text: S\n  collection-type: heap\n"
        "  group-position: x.y\nibooks:\n  no such: 1\n---\n\n# One\n",
        [],
    ),
    "font": (book("# One\n\nText.\n"), ["--epub-embed-font=face.ttf", "--epub-embed-font=face.ttf"]),
    "title-markup": (
        "---\ntitle: A *b* $x$ ^[note] ![i](pic.png)\nlang: en\n---\n\nLead.\n\n# One\n",
        ["--toc"],
    ),
    "css-urls": (book("# One\n"), ["--css=urls.css"]),
    "citations": (
        "---\ntitle: T\nlang: en\nreferences:\n- id: a:b\n  type: book\n  title: Big Book\n"
        "  author: [{family: Doe, given: J}]\n  issued: 1999\n---\n\n# One\n\nSee [@a:b].\n\n# References\n",
        ["--citeproc", "--toc"],
    ),
    "line-breaks-in-heading": (book("# One\\\ntwo [span]{#in:h .x}\n\nText.\n\n#\n\n# **\n"), ["--toc"]),
    "raw-old-html": (
        book(
            "# Old\n\n<p align=center><img align=left width=50% height=20px src=pic.png><font color=red>red</font> "
            "<a name=here>x</a> <tt>t</tt> <strike>s</strike> <big>b</big> <foo>f</foo><o:p>w</o:p></p>\n\n"
            "<table border=1 width=100% cellpadding=3><tr bgcolor=yellow><td align=right valign=top nowrap>1<th>2</table>\n\n"
            "<center><h2 id=mid>Mid</h2></center>\n\n[to](#here) <a href=#mid>mid</a> <a href=#next>next</a>\n\n"
            "<style>.q > p { color: red }</style>\n\n<script>if (1 < 2 && 3 > 2) { document.title = 'x'; }</script>\n\n"
            "<iframe src=\"https://example.com/v?a=1&b=2\" title=\"A clip\" width=10></iframe>\n\n"
            "<picture><source srcset=\"pic.png 2x\"><img src=pic.png alt=P onclick=x()></picture>\n\n"
            "<svg viewBox=\"0 0 9 9\"><defs><path id=\"p\" d=\"M0 0\"/></defs><use xlink:href=\"#p\"/><a xlink:href=\"#q\"><rect width=\"9\" "
            "height=\"9\" inkscape:label=\"r\"/></a><sodipodi:view/></svg>\n\n<math><mi>x</mi></math>\n\n"
            "# Next {#next}\n\n<li>stray<td>cell<p>a<div>b</p></div></b></section>\n\nAfter <b><i>x</b></i> <a href=\"a.html\">y<a href=\"b.html\">z</a>.\n"
        ),
        ["--toc"],
    ),
    "math-svg": (book("# Math $x^2$\n\n$$\\frac{a}{b}$$\n"), ["--math-method=svg", "--toc"]),
    "math-text": (book("# Math $x^2$\n\n$$\\frac{a}{b}$$\n"), ["--math-method=mathjax", "--toc"]),
    "font-names": (
        book("# One\n"),
        ["--epub-embed-font=2 Face.otf", "--epub-embed-font=face.ttf", "--css=fonts.css"],
    ),
    "all-roles": (
        "---\ntitle: T\nlang: en\ncreator:\n"
        + "".join(f"- role: {role}\n  text: P\n" for role in ("aut", "edt", "wit", "Illustrator", "vac", "zz"))
        + "---\n\n# One\n\nText.\n",
        [],
    ),
    "template": (book("Lead.\n\n# One *a*\n\nText.\n"), ["--template=page.html"]),
    "language-list": (
        "---\ntitle: T\nlanguage: [en, fr-CA, zh_TW]\n---\n\n# One\n\nText.\n",
        [],
    ),
    "image-types": (
        book("# One\n\n![Old](dot.bmp) ![Paper](page.pdf) ![Moving](move.gif)\n"),
        ["--epub-cover-image=dot.bmp"],
    ),
    "nested-notes": (book("# One\n\n| a^[x] | b |\n|--|--|\n| c^[y] | d |\n\n: Cap^[z]\n"), []),
}


def run(args):
    cases = {name: case for name, case in CASES.items() if args.only in (None, name)}
    if not cases:
        print(f"epubcheck_matrix: no case has the name {args.only}", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="epubcheck-matrix-") as scratch:
        folder = Path(args.keep or scratch).resolve()
        folder.mkdir(parents=True, exist_ok=True)
        for name, data in FILES.items():
            (folder / name).write_bytes(data)

        def one(job):
            name, version = job
            source, extra = cases[name]
            output = folder / f"{name}.{version}.epub"
            write(args.weavon, ["--compat=pandoc"] if args.compat else [], job, source, extra, output)
            return output.name, check(args, output)

        jobs = [(name, version) for name in cases for version in ("epub2", "epub3")]
        with ThreadPoolExecutor(max_workers=6) as pool:
            results = list(pool.map(one, jobs))
    bad = 0
    for name, messages in results:
        bad += bool(messages)
        print(f"{'FAIL' if messages else 'pass'} {name}")
        for severity, code, text, where in messages:
            print(f"     {severity} {code} {where} {text[:240]}")
    print(f"epubcheck_matrix: {len(results)} books, {len(results) - bad} with 0 messages, {bad} with messages")
    return int(bad > 0)


def write(program, flags, job, source, extra, output):
    output.unlink(missing_ok=True)
    command = [str(Path(program).resolve()), "-f", "markdown", "-t", job[1], *flags, *extra]
    subprocess.run(
        [*command, "-o", str(output)],
        input=source.encode(),
        cwd=output.parent,
        check=True,
        timeout=60,
        env={**os.environ, "SOURCE_DATE_EPOCH": "1700000000"},
    )


def check(args, output):
    result = subprocess.run(
        [args.java, "-jar", args.epubcheck, str(output), "--json", "-", "-q"],
        capture_output=True,
        check=False,
    )
    report = json.loads(result.stdout)
    rows = []
    for message in report["messages"]:
        if message["severity"] in ("FATAL", "ERROR", "WARNING"):
            place = (message.get("locations") or [{}])[0]
            where = f"{place.get('path', '')}:{place.get('line', '')}"
            rows.append((message["severity"], message["ID"], message["message"], where))
    if bool(rows) != bool(result.returncode) and any(row[0] != "WARNING" for row in rows):
        raise RuntimeError(f"EPUBCheck exit code {result.returncode} disagrees with its report")
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--weavon", required=True)
    parser.add_argument("--epubcheck", required=True)
    parser.add_argument("--java", default="java")
    parser.add_argument("--compat", action="store_true")
    parser.add_argument("--only")
    parser.add_argument("--keep")
    try:
        return run(parser.parse_args())
    except (OSError, subprocess.CalledProcessError, ValueError, RuntimeError) as error:
        print(f"epubcheck_matrix: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
