"""The markup of the weavon.org homepage.

`build_site.py` calls `home_main()`, `colophon()`, and `home_extras()`. Each
number on the page comes from the receipts in `site_data.py` and
`site_copy.py`. The page works without JavaScript, and the scripts `app.js`,
`physics.js`, and `home.js` only animate and switch what this module renders.
"""

from __future__ import annotations

import json
import math
from html import escape

import brand
import site_copy
import site_data as D
import site_paper

COPY_SVG = (
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true">'
    '<rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/>'
    '<path d="M10.5 3.5v-.5a1.5 1.5 0 0 0-1.5-1.5H4A1.5 1.5 0 0 0 2.5 3v5A1.5 1.5 0 0 0 4 9.5h.5"/></svg>'
)
REPLAY_SVG = (
    '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true">'
    '<path d="M2.5 8a5.5 5.5 0 1 0 1.7-4"/><path d="M2.5 2.5v3h3"/></svg>'
)
LOGO = brand.origami_body("currentColor")

LANES = [("weavon", "me"), ("pandoc", "ref")]
DEFAULT_CASE = "md-html"

# The format sheets of the hero, and the workload of each.
SHEETS = [("md", "Markdown", "md-html"), ("tex", "LaTeX", "latex-json"), ("docx", "Word document", "docx-json"), ("html", "HTML", "html-json"), ("pdf", "PDF", None)]
PDF_NOTE = "embedded engine · no TeX"

V03_SPOTLIGHT_SLUGS = ["md-html", "docx-json", "md-html-nohl", "html-json", "json-html", "cm-json"]

PREVIEW_CSP = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;"
SAMPLE_MD = f"# Hello, weavon\n\nPandoc **compatible**. Written in *Rust*.\n\n- {D.NATIVE_INPUT_FORMATS} native readers\n- {D.NATIVE_OUTPUT_FORMATS} native writers\n\n> PDF without TeX."
# The <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> HTML output of SAMPLE_MD. The preview shows it before the WebAssembly module loads.
SAMPLE_HTML = (
    '<h1 id="hello-weavon">Hello, weavon</h1>\n<p>Pandoc <strong>compatible</strong>. Written in <em>Rust</em>.</p>\n'
    f"<ul>\n<li>{D.NATIVE_INPUT_FORMATS} native readers</li>\n<li>{D.NATIVE_OUTPUT_FORMATS} native writers</li>\n</ul>\n<blockquote>\n<p>PDF without TeX.</p>\n</blockquote>\n"
)


def attr(value: object) -> str:
    text = value if isinstance(value, str) else json.dumps(value, separators=(",", ":"), ensure_ascii=False)
    return escape(text, quote=True)


def fmt(value: float, digits: int) -> str:
    return f"{value:,.{digits}f}"


def inline_code(text: str) -> str:
    parts = text.split("`")
    return "".join(f"<code>{escape(part)}</code>" if i % 2 else escape(part, quote=False) for i, part in enumerate(parts))


# --------------------------------------------------------------------------
# Receipts


def release_cases(bench: dict) -> dict[str, dict]:
    return {
        slug: {
            "label": row["name"], "ms": row["weavonMs"], "rss": row["weavonPeakRssMiB"],
            "pandocMs": row["pandocMs"], "pandocRss": row["pandocPeakRssMiB"], "x": row["speedup"],
        }
        for slug, row in zip(D.WALL_SLUGS, bench["wallTime"]["rows"], strict=True)
    }


def bench_data(bench: dict) -> dict:
    cases = [
        {"k": slug, "r": [[case["ms"], case["rss"]], [case["pandocMs"], case["pandocRss"]]], "x": case["x"]}
        for slug, case in release_cases(bench).items()
    ]
    sizes = {item["key"]: item["bytes"] for item in bench["binarySize"]}
    size = [round(sizes[key] / 1e6, 2) for key, _ in LANES]
    tools = [{"n": key, "v": bench[key + "Version"], flag: True} for key, flag in LANES]
    return {"tools": tools, "cases": cases, "size": size}


def preview_style(dark: bool) -> str:
    """The CSS of the sandboxed HTML preview, in one theme."""
    ink, paper, muted, wash, rule = ("#fafafa", "#080808", "#9e9e9e", "250,250,250", "#262626") if dark else ("#080808", "#fafafa", "#656565", "8,8,8", "#e2e2e2")
    return (
        f"html{{color-scheme:{'dark' if dark else 'light'}}}"
        f"body{{margin:0;padding:16px 22px 24px;font:15px/1.6 -apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif;color:{ink};background:{paper}}}"
        "h1{font-size:34px;line-height:1;letter-spacing:-.045em;font-weight:600;margin:6px 0 18px}"
        "h2,h3,h4{font-size:15px;font-weight:600;margin:18px 0 6px}p{margin:0 0 12px}ul,ol{margin:0 0 12px;padding-left:20px}"
        f"blockquote{{margin:0 0 12px;padding-left:14px;border-left:2px solid {ink};color:{muted}}}blockquote p{{margin:0}}"
        f"code{{font:.9em ui-monospace,'SF Mono',Menlo,monospace;background:rgba({wash},.07);padding:1px 5px;border-radius:4px}}"
        f"pre{{background:rgba({wash},.05);padding:12px;border-radius:6px;overflow:auto}}pre code{{background:none;padding:0}}"
        f"a{{color:inherit}}table{{border-collapse:collapse}}th,td{{border-bottom:1px solid {rule};padding:4px 12px 4px 0;text-align:left}}"
    )


def preview_doc(html: str) -> str:
    """The srcdoc of the preview with a trusted head and CSP before the converted HTML."""
    style = preview_style(False) + "@media (prefers-color-scheme: dark){" + preview_style(True) + "}"
    return f'<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="{PREVIEW_CSP}"><style>{style}</style>{html}'


# --------------------------------------------------------------------------
# Small parts


def tab_buttons(items: list[tuple[str, str, dict]], selected: str, role: str = "tab") -> str:
    state = "aria-selected" if role == "tab" else "aria-checked"
    out = []
    for key, label, data in items:
        extra = "".join(f' data-{name}="{attr(value)}"' for name, value in data.items() if value is not None)
        out.append(f'<button type="button" role="{role}" {state}="{"true" if key == selected else "false"}" data-k="{key}"{extra}>{escape(label)}</button>')
    return "".join(out)


def installers(keys: list[str]) -> list[tuple[str, str, dict]]:
    tabs = {key: (base, pandoc, system) for key, _, base, pandoc, _, system in site_copy.INSTALL_TABS}
    tabs["pip"] = ("pip install weavon", None, None)
    tabs["npm"] = ("npm install weavon", None, None)
    labels = {"unix": "sh", "brew": "brew", "cargo": "cargo", "pip": "pip", "npm": "npm", "windows": "ps1"}
    out = []
    for key in keys:
        base, pandoc, system = tabs[key]
        out.append((labels[key], labels[key], {"cmd": base, "pd": pandoc, "os": system}))
    return out


def as_pandoc_switch(switch_id: str) -> str:
    return f'<button class="switch" id="{switch_id}" type="button" role="switch" aria-checked="false"><i aria-hidden="true"></i>--as-pandoc</button>'


def copy_button(target: str, label: str, text: str = "") -> str:
    shown = f'<span class="copy-label">{text}</span>' if text else ""
    return f'<button class="copy" type="button" data-copy-target="#{target}" aria-label="{escape(label)}">{COPY_SVG}{shown}</button>'


def sec_head(slug: str, title: str, side: str = "") -> str:
    return f'<div class="sec-head"><h2 class="h2" id="{slug}-h">{title}</h2>{side}</div>'


# --------------------------------------------------------------------------
# Hero


SHEET_BODY = {
    "md": '<span class="sh-tag">.md</span><div class="sh-row"><b class="sh-g">#</b><i class="k" style="width:58%"></i></div>'
          '<i style="width:100%"></i><i style="width:94%"></i><i style="width:62%"></i>'
          '<div class="sh-row"><b class="sh-g s">-</b><i style="width:66%"></i></div>'
          '<div class="sh-row"><b class="sh-g s">-</b><i style="width:48%"></i></div>'
          '<div class="sh-q"><i style="width:88%"></i><i style="width:52%"></i></div>',
    "tex": '<span class="sh-tag">.tex</span><i class="k" style="width:50%"></i><i style="width:100%"></i><i style="width:80%"></i>'
           '<div class="sh-math"><em>e</em><sup>iπ</sup> + 1 = 0</div>'
           '<div class="sh-frac"><i style="width:34%"></i><b></b><i style="width:22%"></i></div>'
           '<i style="width:96%"></i><i style="width:70%"></i>',
    "docx": '<span class="sh-tag">.docx</span><i class="k" style="width:64%"></i><i style="width:100%"></i><i style="width:86%"></i>'
            '<div class="sh-tbl">' + "<span></span>" * 9 + '</div><i style="width:92%"></i><i style="width:58%"></i>',
    "html": '<span class="sh-tag">.html</span><div class="sh-code"><span>&lt;h1&gt;</span><i class="k" style="width:40%"></i></div>'
            '<div class="sh-code"><span>&lt;p&gt;</span><i style="width:62%"></i></div>'
            '<div class="sh-code in"><i style="width:84%"></i></div><div class="sh-code in"><i style="width:56%"></i></div>'
            '<div class="sh-code"><span>&lt;ul&gt;</span></div>'
            '<div class="sh-code in"><span>&lt;li&gt;</span><i style="width:44%"></i></div>'
            '<div class="sh-code in"><span>&lt;li&gt;</span><i style="width:32%"></i></div>',
    "pdf": '<span class="sh-tag">.pdf</span><i class="k" style="width:76%;height:12px"></i><i style="width:44%"></i>'
           '<div class="sh-cols"><div><i style="width:100%"></i><i style="width:92%"></i><i style="width:100%"></i><i style="width:70%"></i></div>'
           '<div><div class="sh-fig"></div><i style="width:84%"></i></div></div>'
           '<i style="width:100%"></i><i style="width:64%"></i><div class="sh-foot"><i style="width:30%"></i><span>1</span></div>',
}
SHEET_FRONT = '<svg class="fr" viewBox="0 0 210 280" aria-hidden="true"><path class="pg" d="M1 1H176L209 34V279H1Z"/></svg>'
SHEET_BACK = (
    '<div class="bk" aria-hidden="true"><svg class="fr" viewBox="0 0 210 280"><path class="pg" d="M34 1H209V279H1V34Z"/>'
    f'<path class="dog" d="M34 1V34H1Z"/><g transform="translate(63 98) scale(1.32)">{LOGO}</g></svg><i class="lit"></i></div>'
)
SHEET_EAR = (
    '<div class="ear" aria-hidden="true"><svg class="ea" viewBox="0 0 46.67 23.33"><path class="pg" d="M0 23.33L23.33 0L46.67 23.33"/></svg>'
    '<svg class="eb" viewBox="0 0 46.67 23.33"><path class="dog" d="M0 0L23.33 23.33L46.67 0Z"/></svg></div>'
)
LEAVES = {"md": 3, "tex": 4, "docx": 5, "html": 3, "pdf": 7}
LEAF = 2
GEO = {"cx": 310, "cy": 244, "rad": 520, "ang": [0, -9, 9, -17, 17], "gap": 30, "cam": [-13, 7]}
RULER = {"x0": 40, "step": 18, "n": 31, "zone": 108}


def sheet_pose(slot: int) -> str:
    th = math.radians(GEO["ang"][slot])
    x, y, z = math.sin(th) * GEO["rad"], (1 - math.cos(th)) * GEO["rad"], -slot * GEO["gap"]
    rx, ry = GEO["cam"]
    return (f"rotateX({rx}deg) rotateY({ry}deg) translate3d({x:.2f}px,{y:.2f}px,{z:.2f}px) "
            f"rotate({GEO['ang'][slot]}deg) rotateX(0deg) rotateY(0deg) scale(1)")


def sheet_leaves(leaves: int) -> str:
    return "".join(
        f'<svg class="lf" viewBox="0 0 210 280" aria-hidden="true" style="transform:translateZ({-i * LEAF:g}px)"><path d="M1 1H176L209 34V279H1Z"/></svg>'
        for i in range(1, leaves)
    )


def deck_ruler() -> str:
    ticks = []
    for i in range(RULER["n"]):
        major = i % 6 == 3 or i in (0, RULER["n"] - 1)
        klass = ' class="m"' if major else ""
        ticks.append(f'<i{klass} style="left:{RULER["x0"] + i * RULER["step"]}px"></i>')
    centre = RULER["x0"] + RULER["zone"] / 2
    return (f'<div class="ruler" id="deckRuler" role="slider" tabindex="0" aria-label="Document format" aria-valuemin="1" aria-valuemax="{len(SHEETS)}" aria-valuenow="1" aria-valuetext="{SHEETS[0][1]}" data-ruler=\'{json.dumps(RULER)}\'><b></b>{"".join(ticks)}'
            f'<span class="needle" style="transform:translateX({centre:g}px)"></span></div>')


def ticker_text(io: str, ms: float | None = None, x: float | None = None, note: str | None = None) -> str:
    tail = note if note else f"v{D.MEASURED_VERSION} · {fmt(ms, 2)} ms · {fmt(x, 1)}× faster"
    return f"<b>{escape(io)}</b> · {escape(tail)}"


def hero(cases: dict[str, dict]) -> str:
    sheets, pills = [], []
    for slot, (key, label, slug) in enumerate(SHEETS):
        depth = (LEAVES[key] - 1) * LEAF
        sheets.append(
            f'<div class="sheet" data-f="{key}" role="button" tabindex="{0 if slot == 0 else -1}" aria-label="{label}" '
            f'style="--t:{depth:g}px;z-index:{10 - slot};transform:{sheet_pose(slot)}">'
            f'<i class="cast"></i>{SHEET_BACK}{sheet_leaves(LEAVES[key])}'
            f'<div class="fc">{SHEET_FRONT}<div class="sh-in" aria-hidden="true">{SHEET_BODY[key]}</div><i class="lit"></i></div>{SHEET_EAR}</div>'
        )
        if slug:
            case = cases[slug]
            data = {"io": slug.replace("-", " -> "), "rel": f"v{D.MEASURED_VERSION}", "ms": case["ms"], "x": case["x"]}
        else:
            data = {"io": "md -> pdf", "note": PDF_NOTE}
        pills.append((key, key, data))
    first = pills[0][2]
    hero_tabs = installers(["unix", "brew", "cargo", "windows"])
    letters = "".join(f'<span style="--i:{i}" aria-hidden="true">{c}</span>' for i, c in enumerate("weavon"))
    return f"""<section class="splash" id="hero" aria-labelledby="h1">
<div class="hw">
<div class="hero-copy">
<h1 class="mega" id="h1" aria-label="weavon">{letters}</h1>
<p class="claim">Drop-in Pandoc {D.PANDOC_VERSION} <span>in {D.BINARY_BYTES["weavon"] / 1e6:.2f} MB of Rust as of v{D.RELEASE_BINARY_VERSION}.</span></p>
<div class="term inv slab" id="heroTerm">
<div class="term-head">
<div class="seg" role="tablist" aria-label="Installer" data-seg="hero">{tab_buttons(hero_tabs, "sh")}</div>
<span class="grow"></span>
{as_pandoc_switch("asPandoc")}
{copy_button("heroCmd", "Copy install command")}
</div>
<div class="term-line"><span class="ps" aria-hidden="true">$</span><code id="heroCmd">{escape(hero_tabs[0][2]["cmd"])}</code><span class="caret" aria-hidden="true"></span></div>
</div>
</div>
<div class="stage-wrap">
<div class="deck-box" id="deckBox">
<div class="deck" id="deck" data-geo='{json.dumps(GEO)}'>
<svg class="deck-art" viewBox="0 0 620 460" aria-hidden="true"><g class="reg"><circle cx="24" cy="24" r="6"/><path d="M12 24h24M24 12v24"/><circle cx="596" cy="24" r="6"/><path d="M584 24h24M596 12v24"/></g></svg>
<div class="floor" id="floor" aria-hidden="true"></div>
{"".join(sheets)}
{deck_ruler()}
</div>
</div>
<div class="deck-ui">
<p class="ticker num" id="ticker">{ticker_text(first["io"], first["ms"], first["x"])}</p>
<div class="seg fmt" role="tablist" aria-label="Format" data-seg="fmt">{tab_buttons(pills, "md")}</div>
</div>
</div>
</div>
</section>"""


def axis_ticks(top: float, most: int) -> list[float]:
    """Tick values from zero to the first round value at or above `top`, with at most `most` intervals."""
    mag = 10 ** math.floor(math.log10(top / most))
    step = next(m * mag for m in (1, 2, 2.5, 5, 10) if math.ceil(top / (m * mag)) <= most)
    return [round(step * i, 9) for i in range(math.ceil(top / step) + 1)]


def axis(ticks: list[float], klass: str, unit: str, extra: str = "") -> str:
    """A tick row under a chart. The last tick carries the unit."""
    top = ticks[-1]
    digits = 0 if all(float(t).is_integer() for t in ticks) else 1
    spans = "".join(f'<span style="--x:{t / top:.4f}">{fmt(t, digits)}{unit if t == top else ""}</span>' for t in ticks)
    return f'<div class="{klass} num" aria-hidden="true"{extra}>{spans}</div>'


def delta_rows(rows: list[tuple[str, float, float]]) -> str:
    """Compare both tools on a shared scale that starts at zero."""
    ticks = axis_ticks(max(max(old, new) for _, old, new in rows), 5)
    top = ticks[-1]
    items = []
    for i, (name, old_ms, new_ms) in enumerate(rows):
        items.append(
            f'<li class="dl" style="--i:{i}"><span class="dl-n">{escape(name)}</span>'
            f'<span class="dl-bar" aria-hidden="true"><i class="dl-old" style="--o:{old_ms / top:.4f}"></i><i class="dl-new" style="--w:{new_ms / top:.4f}"></i></span>'
            f'<span class="dl-t num">{fmt(old_ms, 2)} <s>→</s> {fmt(new_ms, 2)} ms</span>'
            f'<b class="dl-x num">{old_ms / new_ms:.2f}×</b>'
            "</li>"
        )
    return f'<ol class="delta">{"".join(items)}</ol>' + axis(ticks, "dl-ax", " ms")


def v03_section(facts: dict, cases: dict[str, dict]) -> str:
    ledger = [
        (facts["units_pct"], f'Stored Pandoc {D.PANDOC_VERSION} conformance tests passed, {D.CONFORMANCE_REGRESSIONS} regressions'),
        (f"{D.ratio_num(D.HEADLINE_SUMMARY['speedGeomean'])}<i>×</i>", f"Weavon {D.MEASURED_VERSION} against Pandoc {D.HEADLINE_BENCH['versions']['pandoc']}, geometric mean on {D.WALL_METHOD['platform']}"),
        (f'{facts["speed_min"]} to {facts["speed_max"]}<i>×</i>', f"Range of the {len(D.WALL_ROWS)} workloads in v{D.MEASURED_VERSION}"),
        (f'{D.BINARY_BYTES["weavon"] / 1e6:.2f}<i>MB</i>', f"macOS ARM64 v{D.RELEASE_BINARY_VERSION} release binary"),
    ]
    cells = "".join(f'<div class="v3-cell"><dt>{escape(cap)}</dt><dd class="num">{val}</dd></div>' for val, cap in ledger)
    rows = []
    for slug in V03_SPOTLIGHT_SLUGS:
        c = cases[slug]
        rows.append((c["label"], c["pandocMs"], c["ms"]))
    log = "".join(
        f'<details class="fold"><summary><span class="v3-n num">{i:02d}</span><span class="v3-t">{escape(title)}</span></summary>'
        f'<p>{inline_code(body)}</p><pre class="v3-ex"><span class="ps" aria-hidden="true">$ </span><kbd>{escape(command)}</kbd></pre></details>'
        for i, (title, body, command) in enumerate(D.V03_HIGHLIGHTS, 1)
    )
    side = '<a class="link" href="./benchmarks.html#wall-time">All benchmarks</a>'
    return f"""<section class="sec v03-sec" id="v03" aria-labelledby="v03-h">
<div class="hw">
{sec_head("v03", f"v{D.WEAVON_VERSION}", side)}
<p class="v3-lead rv">Version {D.WEAVON_VERSION} matches {facts["units_pass"]} of {facts["units_total"]} Pandoc {D.PANDOC_VERSION} test units. <span>The report lists <a href="./dashboard.html">{facts["deliberate_units"]} intentional differences</a>.</span></p>
<dl class="v3-ledger rv">{cells}</dl>
<div class="v3-grid">
<div class="v3-col rv">
<h3 class="v3-k">Median wall time, Pandoc {D.HEADLINE_BENCH["versions"]["pandoc"]} to Weavon {D.MEASURED_VERSION}</h3>
{delta_rows(rows)}
</div>
<div class="v3-col rv">
<h3 class="v3-k">What changed</h3>
<div class="v3-log">{log}</div>
</div>
</div>
</div>
</section>"""


# --------------------------------------------------------------------------
# Bench


def bench(data: dict) -> str:
    index = next(i for i, case in enumerate(data["cases"]) if case["k"] == DEFAULT_CASE)
    case = data["cases"][index]
    ratios = {"time": [c["x"] for c in data["cases"]], "rss": [round(c["r"][-1][1] / c["r"][0][1], 1) for c in data["cases"]]}
    axes = {mode: axis_ticks(max(values), 5) for mode, values in ratios.items()}
    top = axes["time"][-1]
    items = []
    for i, c in enumerate(data["cases"]):
        on = "true" if i == index else "false"
        items.append(
            f'<li><button type="button" role="radio" aria-checked="{on}" tabindex="{0 if i == index else -1}" data-i="{i}"><span>{c["k"]}</span><span class="num" data-r>{fmt(c["x"], 1)}×</span>'
            f'<i class="wl-v" aria-hidden="true" style="--r:{c["x"] / top:.4f};--i:{i}"></i></button></li>'
        )
    items.append("<li>" + "".join(axis(ticks, "wl-ax", "×", f' data-m="{mode}" data-top="{ticks[-1]:g}"' + ("" if mode == "time" else " hidden")) for mode, ticks in axes.items()) + "</li>")
    times = [row[0] if row else None for row in case["r"]]
    longest = max(t for t in times if t is not None)
    lanes = []
    for (key, flag), tool, value in zip(LANES, data["tools"], times):
        klass = "lane" + (f" {flag}" if flag else "") + (" na" if value is None else " done")
        scale = "0" if value is None else f"{value / longest:.4f}"
        shown = "n/a" if value is None else f"{fmt(value, 2)} ms"
        lanes.append(
            f'<div class="{klass}"><div class="nm">{key}<small class="num">{tool["v"]}</small></div>'
            f'<div class="track"><span class="lbar" style="transform:scaleX({scale})"></span></div><div class="val num">{shown}</div></div>'
        )
    metric = tab_buttons([("time", "time", {}), ("rss", "rss", {}), ("size", "size", {})], "time", role="radio")
    side = (
        f'<div class="bench-ctrl"><span class="bench-date num">{escape(D.WALL_METHOD["date"])} · Weavon {data["tools"][0]["v"]} · Pandoc {data["tools"][1]["v"]}</span>'
        f'<div class="seg" role="radiogroup" aria-label="Metric" data-seg="metric">{metric}</div>'
        f'<button class="copy" id="replay" type="button" aria-label="Replay the race">{REPLAY_SVG}<span>replay</span></button></div>'
    )
    return f"""<section class="bench inv slab sec" id="bench" aria-labelledby="bench-h" data-bench="{attr(data)}">
<span id="benchmarks" class="sr-only" aria-hidden="true"></span>
<div class="hw">
{sec_head("bench", "bench", side)}
<div class="bench-grid">
<ul class="wl rv" id="wl" role="radiogroup" aria-label="Workload">{"".join(items)}</ul>
<div class="rv">
<div class="readout" role="status" aria-atomic="true"><b class="num" id="ro">{fmt(case["x"], 1)}×</b><span id="roLbl">faster than pandoc</span></div>
<div class="lanes" id="lanes">{"".join(lanes)}</div>
</div>
</div>
</div>
</section>"""


# --------------------------------------------------------------------------
# Try


def panel(key: str, cmd: str, left: tuple[str, str], right: tuple[str, str], hidden: bool = True) -> str:
    flag = " hidden" if hidden else ""
    return (
        f'<div class="tab-panel" role="tabpanel" id="t-{key}" aria-labelledby="tb-{key}" data-cmd="{attr(cmd)}"{flag}>'
        f'<div class="tpanes"><div class="tpane"><div class="pane-h">{left[0]}</div><div class="pane-b">{left[1]}</div></div>'
        f'<div class="tpane"><div class="pane-h">{right[0]}</div><div class="pane-b">{right[1]}</div></div></div></div>'
    )


def try_section() -> str:
    tabs = [("md", "md to html"), ("pdf", "pdf"), ("diff", "diff"), ("chunk", "chunk"), ("lua", "lua")]
    buttons = "".join(
        f'<button type="button" role="tab" aria-selected="{"true" if i == 0 else "false"}" aria-controls="t-{key}" id="tb-{key}" tabindex="{0 if i == 0 else -1}">{label}</button>'
        for i, (key, label) in enumerate(tabs)
    )
    styles = f' data-light="{attr(preview_style(False))}" data-dark="{attr(preview_style(True))}"'
    md_panel = (
        '<div class="tab-panel" role="tabpanel" id="t-md" aria-labelledby="tb-md" data-cmd="weavon in.md -o out.html">'
        '<div class="tpanes">'
        '<div class="tpane"><div class="pane-h">in.md</div><div class="pane-b">'
        f'<label class="sr" for="wb-input">Markdown input</label><textarea id="wb-input" spellcheck="false">{escape(SAMPLE_MD)}</textarea></div></div>'
        '<div class="tpane"><div class="pane-h">out.html<span class="wasm-stat num" id="wb-status" aria-live="polite"></span></div>'
        f'<div class="pane-b frame-b"><iframe id="wb-preview" title="HTML output preview" loading="lazy" sandbox="" referrerpolicy="no-referrer"{styles} srcdoc="{attr(preview_doc(SAMPLE_HTML))}"></iframe></div></div>'
        "</div>"
        '<noscript><p class="nojs">The live converter needs JavaScript. The preview shows the output of the sample.</p></noscript>'
        "</div>"
    )
    panels = [
        md_panel,
        panel("pdf", "weavon in.md -o out.pdf --pdf-engine=embedded", ("in.md", "<pre># Hello, weavon\n\n$e^{i\\pi} + 1 = 0$</pre>"),
              ("out.pdf", '<div class="page"><h4>Hello, weavon</h4><p><i>e</i><sup><i>iπ</i></sup> + 1 = 0</p></div>')),
        panel("diff", "weavon diff old.md new.md -o redline.pdf", ("old.md · new.md", "<pre>- Ship in May.\n+ Ship in June, signed.</pre>"),
              ("redline.pdf", '<div class="tprose"><p>Ship in <del>May</del><ins>June, signed</ins>.</p></div>')),
        panel("chunk", "weavon chunk page.md --max-tokens 512 -o chunks.jsonl", ("page.md", "<pre># Guide\n## Install\nRun the script.</pre>"),
              ("chunks.jsonl", '<pre class="nowrap">{"index":0,"heading_path":["Guide","Install"],\n "token_estimate":6}</pre>')),
        panel("lua", "weavon in.md --lua-filter=strong.lua -o out.html", ("strong.lua", "<pre>function Emph(el)\n  return pandoc.Strong(el.content)\nend</pre>"),
              ("out.html", '<div class="tprose"><p>Written in <strong>Rust</strong>.</p></div>')),
    ]
    return f"""<section class="sec" id="try" aria-labelledby="try-h">
<span id="workbench" class="sr-only" aria-hidden="true"></span>
<div class="hw">
{sec_head("try", "try", '<a class="link" href="./pdf-reflow.html">Edit a PDF in your browser</a>')}
<div class="frame rv">
<div class="tabs" role="tablist" aria-label="Examples" id="tryTabs">{buttons}</div>
{site_paper.pipe()}
{"".join(panels)}
<div class="cmd"><span class="ps" aria-hidden="true">$</span><code id="tryCmd">weavon in.md -o out.html</code>{copy_button("tryCmd", "Copy command")}</div>
</div>
</div>
</section>"""


# --------------------------------------------------------------------------
# Spec


def spec(facts: dict, modes: dict) -> str:
    rows = [
        ("formats", f'{facts["native_in"]} native readers · {facts["native_out"]} native writers', f'{facts["in_total"]} readers and {facts["out_total"]} writers in Pandoc {D.PANDOC_VERSION} compat mode'),
        ("parity", f'{facts["units_pass"]} / {facts["units_total"]} stored tests', ""),
        ("filters", f'{facts["lua_equal"]} / {facts["lua_total"]} Lua 5.4', ""),
        ("pdf", "CSS Paged Media · Knuth-Plass", ""),
        ("surfaces", "Books · Diff · RAG · MCP · HTTP", ""),
    ]
    srows = "".join(
        f'<button type="button" class="srow"><span class="k">{k}</span><span class="v num">{escape(v)}</span>'
        + (f'<span class="srow-note">{escape(note)}</span>' if note else "")
        + "</button>"
        for k, v, note in rows
    )
    lines = "".join(f'<div class="mline"><code>{escape(cmd)}</code><span class="r">{escape(result)}</span></div>' for cmd, result in modes["weavon"])
    mode_seg = tab_buttons([("pandoc", "pandoc", {}), ("weavon", "weavon", {})], "weavon", role="radio")
    return f"""<section class="sec" id="spec" aria-labelledby="spec-h">
<span id="workflows" class="sr-only" aria-hidden="true"></span><span id="checked" class="sr-only" aria-hidden="true"></span>
<div class="hw">
{sec_head("spec", "spec", '<a class="link" href="./dashboard.html">Full compatibility report</a>')}
<div class="spec-grid">
<div class="spec-art">{site_paper.diorama([k for k, _, _ in rows], facts["units_pct"])}</div>
<div>
<div class="rows" id="rows">{srows}</div>
<div class="modes inv slab rv" id="modes" data-modes="{attr(modes)}">
<div class="term-head"><div class="seg" role="radiogroup" aria-label="Command" data-seg="mode">{mode_seg}</div></div>
<div class="mbody" id="modeBody">{lines}</div>
</div>
</div>
</div>
</div>
</section>"""


# --------------------------------------------------------------------------
# Install, colophon, and extras


def install() -> str:
    tabs = installers(["unix", "brew", "cargo", "pip", "npm", "windows"])
    return f"""<section class="install inv slab sec" id="install" aria-labelledby="install-h">
<div class="hw">
{sec_head("install", "install")}
<div class="rv">
<div class="inst-ctl"><div class="seg" role="tablist" aria-label="Package manager" data-seg="inst">{tab_buttons(tabs, "sh")}</div>{as_pandoc_switch("instPd")}</div>
<div class="cmdbig"><span class="mute" aria-hidden="true">$</span><code id="instCmd">{escape(tabs[0][2]["cmd"])}</code>{copy_button("instCmd", "Copy install command", "copy")}</div>
</div>
</div>
</section>"""


def home_main(facts: dict, results: dict) -> str:
    cases = release_cases(results)
    md = cases[DEFAULT_CASE]
    modes = {
        "pandoc": [
            ["$ pandoc in.md -o out.html", f"{fmt(md['pandocMs'], 2)} ms · {md['pandocRss']:.1f} MiB"],
            ["$ pandoc in.md -o out.pdf", "needs a TeX engine"],
        ],
        "weavon": [
            ["$ weavon in.md -o out.html", f"v{D.MEASURED_VERSION} · {fmt(md['ms'], 2)} ms · {md['rss']:.1f} MiB · same bytes"],
            ["$ weavon in.md -o out.pdf", PDF_NOTE],
        ],
    }
    return "\n".join([hero(cases), v03_section(facts, cases), bench(bench_data(results)), try_section(), spec(facts, modes), install()])


def colophon() -> str:
    """The lead of the homepage footer: the outline wordmark fills as it scrolls in, over one ink rule."""
    return """<div class="hw colo-top">
<div class="outline" id="outline" aria-hidden="true">weavon</div>
<div class="colo-rule" id="coloGrid" aria-hidden="true"><span class="colo-reg"></span></div>
</div>"""


HOME_DOCK_ITEMS = [("hero", "weavon"), ("v03", f"v{D.WEAVON_VERSION}"), ("bench", "bench"), ("try", "try"), ("spec", "spec"), ("install", "install")]


def dock_item(href: str, num: str, label: str, attrs: str = "") -> str:
    """One dock entry: a mono index that is always visible, and a label that springs open."""
    return f'<a href="{href}"{attrs} aria-label="{escape(label)}"><b class="dk-n num" aria-hidden="true">{num}</b><span class="lbl">{escape(label)}</span></a>'


def home_extras() -> str:
    """The section dock and the shared SVG patterns."""
    dock = "".join(
        dock_item(f"#{slug}", f"{i:02d}", label, f' data-sec="{slug}"' + (' class="on"' if i == 0 else ""))
        for i, (slug, label) in enumerate(HOME_DOCK_ITEMS)
    )
    return f"""<nav class="float-dock sec-dock at-hero" id="secDock" aria-label="Sections"><span class="dock-knob" aria-hidden="true"></span>{dock}</nav>
<svg class="defs" aria-hidden="true" focusable="false"><defs><pattern id="ht-i2" width="7" height="7" patternUnits="userSpaceOnUse"><circle class="ht-dot" cx="3.5" cy="3.5" r="1"/></pattern></defs></svg>"""
