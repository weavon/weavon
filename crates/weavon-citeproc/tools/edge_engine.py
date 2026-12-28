#!/usr/bin/env python3
"""Record citation aliases, date ranges, odd XML values and a GB/T 7714 bibliography.

Set WEAVON_ORACLE_PANDOC to the Pandoc executable, then run python3 -B crates/weavon-citeproc/tools/edge_engine.py.
"""

import json

from document_cases import style
from wave10_engine import CRATE, write

FIXTURES = CRATE / "tests/fixtures"
GBT_REFS = json.loads((FIXTURES / "gbt-7714-refs.json").read_text("utf-8"))
GBT_STYLE = (FIXTURES / "gbt-7714-2015-numeric.csl").read_text("utf-8").replace("\n", "")
REFS = [
    {"id": "new", "type": "book", "title": "New", "other-ids": "old older\tshared"},
    {"id": "second", "type": "book", "title": "Second", "other-ids": "shared plain"},
    {"id": "plain", "type": "book", "title": "Plain", "other-ids": ["listed"]},
    {"id": "number", "type": "book", "title": "Number", "other-ids": 42},
    *GBT_REFS,
]
BIB = ("@book{lamp, ids={light,torch bulb}, title={Lamp}, date={1996/2004}}\n"
       "@inbook{part, crossref={lamp}, title={Part}}")
YEARS = ["1996_2004", "1996-05_2004", "1996_", "in press", "c. 1996", "a_b", "2001", "2003", "", "   ", " x "]
YEARS_BIB = "\n".join(f"@book{{y{n}, title={{T{n}}}, year={{{year}}}}}" for n, year in enumerate(YEARS))
YEARS_RIS = "".join(f"TY  - BOOK\nID  - y{n}\nTI  - T{n}\nPY  - {year}\nER  - \n" for n, year in enumerate(YEARS))
DATES = ["date={}", "date={   }", "date={}, year={2001}", "date={}, year={forthcoming}", "date={x}, year={2001}",
         "origdate={}", "origdate={}, origyear={1999}", "origdate={x}", "origyear={}", "origyear={x}", "urldate={}", "eventdate={}"]
DATES_BIB = "\n".join(f"@book{{d{n}, title={{T{n}}}, {fields}}}" for n, fields in enumerate(DATES))
TITLE = '<text variable="title"/>'
DATE = '<date variable="issued"><date-part name="month"/><date-part name="year" prefix="/"/></date>'
LISTED = f"<bibliography><layout>{TITLE}</layout></bibliography>"


def cite(content, bib=""):
    return style("in-text", f'<citation><layout delimiter="; ">{content}</layout></citation>', bib)


def cases():
    for name, md in [
        ("known", "[@new] [@old; @older] [-@shared]"),
        ("uncited-target", "[@old] [@plain]"),
        ("before-real-id", "[@second] [@plain]"),
        ("list-and-number", "[@plain] [@listed] [@number] [@42]"),
        ("author-in-text", "@new and @old [p. 3]"),
    ]:
        yield f"alias-{name}", cite(TITLE, LISTED), md, [], {}
    yield "alias-nocite-all", cite(TITLE, LISTED), "[@older]", [], {"nocite": "@*"}
    yield "alias-biblatex", cite(TITLE, LISTED), "[@lamp] [@torch] [@bulb] [@part]", ["lamp.bib"], {}
    for form in ["1996_2004", "1996-03_2004-05", "1996_", "_2004", "1996_2004_2005", "-0044_0012", "a_b"]:
        for key in ["literal", "raw"]:
            reference = {"id": "d", "type": "book", "issued": {key: form}}
            yield f"date-{key}-{form}", cite(DATE), "x [@d] y", [], {"references": [reference]}
    md = "[@y0; @y1; @y2; @y3; @y4; @y5; @y6; @y7; @y8; @y9; @y10; @y11] @y0 [p. 33; @y3]"
    for kind in ["bib", "bibtex", "ris"]:
        yield f"date-year-{kind}", cite(TITLE + DATE, f"<bibliography><layout>{TITLE}{DATE}</layout></bibliography>"), md, [f"years.{kind}"], {}
    each = "".join(
        f'<choose><if variable="{name}"><date variable="{name}" prefix=" {name}:"><date-part name="year"/></date>'
        f'<text value="+"/></if></choose>' for name in ["issued", "original-date", "accessed", "event-date"])
    for kind in ["bib", "bibtex"]:
        md = "[" + "; ".join(f"@d{n}" for n in range(len(DATES))) + "]"
        yield f"date-empty-{kind}", cite(TITLE + each), md, [f"dates.{kind}"], {}
    subset = '<!DOCTYPE style [<!ENTITY e "p<![CDATA[x]]><b>q</b><!-- c -->r">]>'
    term_style = cite('<text term="anonymous"/>').replace(
        "</terms>", '<term name="anonymous">[&e;]</term></terms>', 1
    )
    yield "xml-entity-cdata", subset + term_style, "[@new]", [], {}
    yield "xml-attribute-line-feed", cite('<text value="a&#10;b" prefix="( "/>'), "[@new]", [], {}
    md = "引用 [@m1]。多个 [@j1; @m1; @j2; @w1]，页码 [@j2, 34]，[@n1; @c1; @t1]。@m1 说。"
    yield "gbt-7714-zh", GBT_STYLE, md, [], {"lang": "zh-CN"}
    yield "gbt-7714-no-lang", GBT_STYLE, md, [], {}
    md = "\n\n".join([
        "A [@m1] [@j1] [@j2] [@m1] B [@j1]",
        "[@m1] [@j1] [@j2] [@m1]",
        "*A* [@m1]. [@j1]\n[@j2]",
        "A [@m1] [@j1], B [@j2] [@m1] [@j1].",
        "A\\\n[@m1]. [@j1]; [@j2]",
    ])
    for moved in [True, False]:
        yield f"adjacent-notes-{moved}", GBT_STYLE, md, [], {"notes-after-punctuation": moved}


if __name__ == "__main__":
    write("edge-engine.txt", cases, REFS, {
        "lamp.bib": ("biblatex", BIB), "years.bib": ("biblatex", YEARS_BIB), "years.bibtex": ("bibtex", YEARS_BIB),
        "years.ris": ("ris", YEARS_RIS),
        "dates.bib": ("biblatex", DATES_BIB), "dates.bibtex": ("bibtex", DATES_BIB)})
