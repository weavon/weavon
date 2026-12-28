"""The published size, speed, and feature claims name the release that they describe."""

from __future__ import annotations

import json
import re
import sys
import unittest
from html import unescape
from html.parser import HTMLParser
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import site_data as D

SITE = D.ROOT / "site"
_BYTES = D.BINARY_BYTES["weavon"]
_SPEED = D.HEADLINE_SUMMARY
_MIN = "|".join({re.escape(D.ratio_num(_SPEED["speedMin"])), re.escape(f"{_SPEED['speedMin']:.1f}")})
_MAX = "|".join({re.escape(D.ratio_num(_SPEED["speedMax"])), re.escape(f"{_SPEED['speedMax']:.1f}")})


def measured_figures() -> set[str]:
    """Each conversion, startup, WebAssembly, and archive figure of the measured release."""
    cold, wasm = D.COLD_START, D.WASM_SPEED
    figures = {f"{cold['weavonMs']:.2f} ms", f"{cold['pandocMs']:.2f} ms"}
    figures |= {f"{cold[key]:.2f} MiB" for key in ("weavonRssMiB", "pandocRssMiB")}
    for _, weavon_ms, pandoc_ms, _, _ in D.WALL_ROWS:
        figures |= {f"{weavon_ms:.2f} ms", f"{pandoc_ms / weavon_ms:.1f}x"}
    for _, raw, gzipped in D.WASM_BUNDLES:
        figures |= {f"{raw / 2**20:.2f} MiB", f"{gzipped / 2**20:.2f} MiB", f"{raw:,}", f"{gzipped:,}"}
    figures |= {f"{wasm[key]:.2f} ms" for key in wasm if key.endswith("Ms")}
    figures |= {f"{row[5] / 1e6:.2f} MB" for row in D.RELEASE_BINARY_SIZES}
    return figures


FIGURE = re.compile(
    "|".join(
        [
            re.escape(f"{_BYTES / 1e6:.2f} MB"),
            re.escape(f"{_BYTES / 2**20:.2f} MiB"),
            re.escape(f"{_BYTES:,}"),
            rf"\b{re.escape(D.ratio_num(_SPEED['speedGeomean']))}\s*[x×](?!\w)",
            rf"\b(?:{_MIN})\s*[x×]?\s*to\s*(?:{_MAX})\b",
            rf"\b(?:{_MAX})\s*[x×](?!\w)",
            *(rf"(?<![\d.,]){re.escape(figure)}" for figure in sorted(measured_figures())),
        ]
    )
)
EARLIER_FEATURES = (
    "Notion",
    "Confluence",
    "x_charts",
    "weavon merge",
    "mail merge",
    "Word to PDF",
    "weavon setup pandoc",
    "--max-memory",
    "weavon mcp --max-input",
    "terminal progress",
    "weavon edit",
    "weavon preflight",
    "weavon index",
    "weavon grep",
    "weavon read",
    "prompt injection",
    "evidence bundles",
)
_MAJOR, _MINOR, _PATCH = D.WEAVON_VERSION.split(".")
RELEASE_LINE_NAME = rf"(?:\bv|\b(?:Weavon|[Vv]ersion|release) ){_MAJOR}\.{_MINOR}(?![.\d])"
MEASURED_RELEASES = {D.MEASURED_VERSION, D.RELEASE_BINARY_VERSION} - {D.WEAVON_VERSION}
EARLIER_PATCH_NAMES = [
    rf"(?<![\w.])v?{_MAJOR}\.{_MINOR}\.{patch}(?!\.?\d)"
    for patch in range(int(_PATCH))
    if f"{_MAJOR}.{_MINOR}.{patch}" not in MEASURED_RELEASES
]
EARLIER_NAME = re.compile("|".join([RELEASE_LINE_NAME, *EARLIER_PATCH_NAMES]))
# A chart, a figure, a table, or a fold names its version once, in its title, caption, or legend.
CONTAINER = re.compile(
    r'<details class="fold".*?</details>|<figure\b.*?</figure>|<table\b.*?</table>|<svg\b.*?</svg>'
    r'|<section\b[^>]*\bdata-(?:bench|race)=.*?</section>'
    r'|<ul class="legend">.*?</ul>\s*<ul class="bars">.*?</ul>'
    r'|<h3 class="v3-k">[^<]*</h3>\s*<ol class="delta">.*?</ol>',
    re.S,
)
BLOCK = re.compile(
    r"</?(?:p|li|div|section|h[1-6]|details|summary|figcaption|title|header|footer|nav|ul|ol|dl"
    r"|article|aside|main|figure|br|tr|caption|blockquote|pre|label|button|a)\b[^>]*>"
)
ATTRIBUTE = re.compile(r'\b(?:content|alt|aria-label|title)="([^"]*)"')


def text(markup: str) -> str:
    return re.sub(r"\s+", " ", unescape(re.sub(r"<[^>]+>", " ", markup))).strip()


def sentences(prose: str) -> list[str]:
    return re.split(r"(?<=[.?])\s+(?=[A-Z])", prose)


def strings(value: object) -> list[str]:
    if isinstance(value, dict):
        return [s for v in value.values() for s in strings(v)]
    if isinstance(value, list):
        return [s for v in value for s in strings(v)]
    return [value] if isinstance(value, str) else []


class ScriptStyleSpans(HTMLParser):
    def __init__(self, raw: str) -> None:
        super().__init__(convert_charrefs=False)
        self.raw = raw
        self.line_starts = [0, *(i + 1 for i, c in enumerate(raw) if c == "\n")]
        self.start: int | None = None
        self.spans: list[tuple[int, int]] = []

    def here(self) -> int:
        line, column = self.getpos()
        return self.line_starts[line - 1] + column

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag in ("script", "style") and self.start is None:
            self.start = self.here()

    def handle_endtag(self, tag: str) -> None:
        if tag in ("script", "style") and self.start is not None:
            self.spans.append((self.start, self.raw.index(">", self.here()) + 1))
            self.start = None


def without_scripts_and_styles(raw: str) -> str:
    parser = ScriptStyleSpans(raw)
    parser.feed(raw)
    parser.close()
    starts = [start for start, _ in parser.spans]
    ends = [end for _, end in parser.spans]
    return " ".join(raw[a:b] for a, b in zip([0, *ends], [*starts, len(raw)]))


def html_units(raw: str) -> list[str]:
    """Each attribute text, structured data string, labelled container, and prose sentence of a page."""
    units = [unescape(m) for m in ATTRIBUTE.findall(raw)]
    for data in re.findall(r'<script type="application/ld\+json">(.*?)</script>', raw, re.S):
        units += strings(json.loads(data))
    body = without_scripts_and_styles(raw)
    units += [text(m) for m in CONTAINER.findall(body)]
    for block in BLOCK.split(CONTAINER.sub(" ", body)):
        units += sentences(text(block))
    return units


def text_units(raw: str) -> list[str]:
    """Each Markdown table with the line above it, and each sentence of the other lines."""
    units: list[str] = []
    lines = raw.splitlines()
    i = 0
    while i < len(lines):
        if lines[i].startswith("|"):
            start = i
            while i < len(lines) and lines[i].startswith("|"):
                i += 1
            units.append("\n".join(lines[start:i]))
        else:
            units += sentences(lines[i])
            i += 1
    return units


def claims() -> dict[str, list[str]]:
    """Each published unit of text, keyed by its file."""
    out = {page.name: html_units(page.read_text(encoding="utf-8")) for page in sorted(SITE.glob("*.html"))}
    for name in ("llms.txt", "llms-full.txt"):
        out[name] = text_units((SITE / name).read_text(encoding="utf-8"))
    feed = (SITE / "feed.xml").read_text(encoding="utf-8")
    out["feed.xml"] = [s for m in re.findall(r"<summary>(.*?)</summary>", feed, re.S) for s in sentences(unescape(m))]
    out["manifest.webmanifest"] = sentences(json.loads((SITE / "manifest.webmanifest").read_text(encoding="utf-8"))["description"])
    card = (SITE / "assets/og-card.svg").read_text(encoding="utf-8")
    out["assets/og-card.svg"] = [text(m) for m in re.findall(r"<title>.*?</title>|<tspan\b.*?</tspan>|<text\b[^>]*>[^<]*</text>", card, re.S)]
    return out


def newest_feed_entry() -> str:
    return re.search(r"<entry>.*?</entry>", (SITE / "feed.xml").read_text(encoding="utf-8"), re.S)[0]


def live_claims() -> dict[str, list[str]]:
    published = claims()
    published["feed.xml"] = sentences(unescape(re.search(r"<summary>(.*?)</summary>", newest_feed_entry(), re.S)[1]))
    for path in sorted(SITE.glob("data/*.json")):
        published[f"data/{path.name}"] = strings(json.loads(path.read_text(encoding="utf-8")))
    for path in sorted(SITE.glob("*.js")):
        published[path.name] = path.read_text(encoding="utf-8").splitlines()
    return published


class ReleaseAttributionTest(unittest.TestCase):
    def test_a_ratio_is_not_a_count_before_a_format_name(self) -> None:
        for ratio in (D.ratio_num(_SPEED["speedGeomean"]), D.ratio_num(_SPEED["speedMax"])):
            with self.subTest(ratio=ratio):
                self.assertIsNone(FIGURE.search(f"read {ratio} of {ratio} xlsx"))
                for claim in (f"{ratio}x faster", f"{ratio} x", f"{ratio}×"):
                    self.assertIsNotNone(FIGURE.search(claim))

    def test_size_and_speed_name_the_measured_release(self) -> None:
        for name, units in claims().items():
            for unit in units:
                if FIGURE.search(unit):
                    with self.subTest(file=name, claim=unit[:120]):
                        self.assertIn(D.MEASURED_VERSION, unit)

    def test_conformance_share_names_the_stored_tests(self) -> None:
        share = f"{100 * D.CONFORMANCE['passing'] / D.CONFORMANCE['total']:.2f}%"
        for name, units in claims().items():
            for unit in units:
                if share in unit:
                    with self.subTest(file=name, claim=unit[:120]):
                        self.assertRegex(unit, r"(?i)\bstored\b|\bconformance\b")

    def test_current_release_does_not_claim_earlier_features(self) -> None:
        added = f"Version {D.WEAVON_VERSION} adds"
        for name, units in claims().items():
            for unit in units:
                if added in unit:
                    with self.subTest(file=name, claim=unit[:120]):
                        self.assertFalse([f for f in EARLIER_FEATURES if f in unit])

    def test_live_text_names_the_current_release(self) -> None:
        for name, units in live_claims().items():
            for unit in units:
                if EARLIER_NAME.search(unit):
                    with self.subTest(file=name, claim=unit[:120]):
                        self.assertIsNone(EARLIER_NAME.search(unit))

    def test_measured_release_is_not_named_as_the_current_release(self) -> None:
        self.assertEqual(re.search(r"<title>([^<]*)</title>", newest_feed_entry())[1], f"Weavon {D.WEAVON_VERSION}")
        home = (SITE / "index.html").read_text(encoding="utf-8")
        heading = re.search(r'<h2\b[^>]*\bid="v03-h"[^>]*>(.*?)</h2>', home, re.S)[1]
        self.assertEqual(text(heading), f"v{D.WEAVON_VERSION}")
        for version in sorted(MEASURED_RELEASES):
            added = re.compile(rf"(?:\b[Vv]ersion |\bWeavon |\bv){re.escape(version)} adds\b")
            for name, units in live_claims().items():
                for unit in units:
                    if added.search(unit):
                        with self.subTest(file=name, claim=unit[:120]):
                            self.assertIsNone(added.search(unit))


if __name__ == "__main__":
    unittest.main()
