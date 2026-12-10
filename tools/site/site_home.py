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

# The tools in the primary release race, in lane order (same-session v0.3.0 vs Pandoc 3.14 run).
LANES = [("weavon", "me"), ("pandoc", "ref")]
DEFAULT_CASE = "md-html"

# The format sheets of the hero, and the workload of each.
SHEETS = [("md", "Markdown", "md-html"), ("tex", "LaTeX", "latex-json"), ("docx", "Word document", "docx-json"), ("html", "HTML", "html-json"), ("pdf", "PDF", None)]
PDF_NOTE = "embedded engine · no TeX"

# Featured workloads for the v0.2 vs v0.3 speed comparison bars on the homepage.
V03_SPOTLIGHT_SLUGS = ["md-html", "docx-json", "md-html-nohl", "html-json", "json-html", "cm-json"]

PREVIEW_CSP = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;"
SAMPLE_MD = "# Hello, weavon\n\nPandoc **compatible**. Written in *Rust*.\n\n- 56 native readers\n- 83 native writers\n\n> PDF without TeX."
# The Pandoc 3.14 HTML output of SAMPLE_MD. The preview shows it before the WebAssembly module loads.
SAMPLE_HTML = (
    '<h1 id="hello-weavon">Hello, weavon</h1>\n<p>Pandoc <strong>compatible</strong>. Written in <em>Rust</em>.</p>\n'
    "<ul>\n<li>56 native readers</li>\n<li>83 native writers</li>\n</ul>\n<blockquote>\n<p>PDF without TeX.</p>\n</blockquote>\n"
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


def release_cases() -> dict[str, dict]:
    """The current release against the current Pandoc target, by workload."""
    return {
        slug: {"label": name, "ms": weavon, "rss": w_rss, "pandocMs": pandoc, "pandocRss": p_rss, "x": round(pandoc / weavon, 1)}
        for slug, (name, weavon, pandoc, w_rss, p_rss) in zip(D.WALL_SLUGS, D.WALL_ROWS)
    }


def bench_data() -> dict:
    """The race data of the current release run against Pandoc."""
    cases = []
    for slug, (_name, w_ms, p_ms, w_rss, p_rss) in zip(D.WALL_SLUGS, D.WALL_ROWS):
        cases.append({"k": slug, "r": [[w_ms, w_rss], [p_ms, p_rss]], "x": round(p_ms / w_ms, 1)})
    size = [round(D.BINARY_BYTES["weavon"] / 1e6, 2), round(D.BINARY_BYTES["pandoc"] / 1e6, 2)]
    versions = {"weavon": D.WEAVON_VERSION, "pandoc": D.PANDOC_VERSION}
    tools = [{"n": key, "v": versions[key], **({flag: True} if flag else {})} for key, flag in LANES]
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
SHEET_FRONT = '<svg class="fr" viewBox="0 0 210 280" aria-hidden="true"><path class="pg" d="M1 1H176L209 34V279H1Z"/><path class="dog" d="M176 1V34H209Z"/></svg>'
SHEET_BACK = (
    '<div class="bk" aria-hidden="true"><svg class="fr" viewBox="0 0 210 280"><path class="pg" d="M34 1H209V279H1V34Z"/>'
    f'<path class="dog" d="M34 1V34H1Z"/><g transform="translate(63 98) scale(1.32)">{LOGO}</g></svg></div>'
)


def ticker_text(io: str, ms: float | None = None, x: float | None = None, note: str | None = None) -> str:
    tail = note if note else f"{fmt(ms, 2)} ms · {fmt(x, 1)}× faster"
    return f"<b>{escape(io)}</b> · {escape(tail)}"


def hero(cases: dict[str, dict]) -> str:
    sheets, pills = [], []
    for key, label, slug in SHEETS:
        sheets.append(
            f'<div class="sheet" data-f="{key}" role="button" tabindex="0" aria-label="{label}">'
            f'<div class="fc">{SHEET_FRONT}<div class="sh-in" aria-hidden="true">{SHEET_BODY[key]}</div></div>{SHEET_BACK}</div>'
        )
        if slug:
            case = cases[slug]
            data = {"io": slug.replace("-", " -> "), "ms": case["ms"], "x": case["x"]}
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
<p class="claim">Drop-in Pandoc {D.PANDOC_VERSION} <span>in {D.BINARY_BYTES["weavon"] / 1e6:.2f} MB of Rust.</span></p>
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
<div class="deck" id="deck">
<svg class="deck-art" viewBox="0 0 620 460" aria-hidden="true"><g class="reg"><circle cx="24" cy="24" r="6"/><path d="M12 24h24M24 12v24"/><circle cx="596" cy="24" r="6"/><path d="M584 24h24M596 12v24"/></g><path class="ink-h" id="deckRuler" d=""/></svg>
<div class="floor" id="floor" aria-hidden="true"></div>
{"".join(sheets)}
</div>
<canvas class="fx-cv" id="fxcv" aria-hidden="true"></canvas>
</div>
<div class="deck-ui">
<p class="ticker num" id="ticker">{ticker_text(first["io"], first["ms"], first["x"])}</p>
<div class="seg fmt" role="tablist" aria-label="Format" data-seg="fmt">{tab_buttons(pills, "md")}</div>
</div>
</div>
</div>
</section>"""


# --------------------------------------------------------------------------
# Plain-language overview and v0.2 vs v0.3 comparison


def delta_rows(rows: list[tuple[str, float, float, str]], compact: bool = False) -> str:
    """Hairline before and after rows: the old time as a hatched track, the new time as an ink bar."""
    items = []
    for i, (name, old_ms, new_ms, note) in enumerate(rows):
        share = max(0.04, new_ms / old_ms)
        items.append(
            f'<li class="dl" style="--i:{i}"><span class="dl-n">{escape(name)}</span>'
            f'<span class="dl-bar" aria-hidden="true"><i class="dl-old"></i><i class="dl-new" style="--w:{share:.4f}"></i></span>'
            f'<span class="dl-t num">{fmt(old_ms, 2)} <s>→</s> {fmt(new_ms, 2)} ms</span>'
            f'<b class="dl-x num">{old_ms / new_ms:.2f}×</b>'
            + (f'<span class="dl-note num">{escape(note)}</span>' if note else "")
            + "</li>"
        )
    klass = "delta compact" if compact else "delta"
    return f'<ol class="{klass}">{"".join(items)}</ol>'


def v03_section(facts: dict, cases: dict[str, dict]) -> str:
    """The v0.3.0 release spread: one sentence, a ledger of deltas, the speed jump, and the change index."""
    ledger = [
        (facts["units_pct"], f'Pandoc {D.PANDOC_VERSION} parity, {D.CONFORMANCE_REGRESSIONS} regressions'),
        (f"{D.ratio_num(D.HEADLINE_SUMMARY['speedGeomean'])}<i>×</i>", f"Faster than Pandoc {D.PANDOC_VERSION}, geometric mean on {D.WALL_METHOD['platform']}"),
        (f'{facts["speed_min"]} to {facts["speed_max"]}<i>×</i>', f"Range of the {len(D.WALL_ROWS)} workloads"),
        (f'{D.BINARY_BYTES["weavon"] / 1e6:.2f}<i>MB</i>', "macOS ARM64 release binary"),
    ]
    cells = "".join(f'<div class="v3-cell"><dt>{escape(cap)}</dt><dd class="num">{val}</dd></div>' for val, cap in ledger)
    rows = []
    for slug in V03_SPOTLIGHT_SLUGS:
        c = cases[slug]
        rows.append((c["label"], c["pandocMs"], c["ms"], ""))
    log = "".join(
        f'<details class="fold"><summary><span class="v3-n num">{i:02d}</span><span class="v3-t">{escape(title)}</span></summary>'
        f'<p>{inline_code(body)}</p></details>'
        for i, (_glyph, title, body) in enumerate(D.V03_HIGHLIGHTS, 1)
    )
    side = '<a class="link" href="./benchmarks.html#wall-time">All benchmarks</a>'
    return f"""<section class="sec v03-sec" id="v03" aria-labelledby="v03-h">
<div class="hw">
{sec_head("v03", "v0.3", side)}
<p class="v3-lead rv">Version {D.WEAVON_VERSION} matches {facts["units_pass"]} of {facts["units_total"]} Pandoc {D.PANDOC_VERSION} test units. <span>Each of the other 46 is an intentional GPL exclusion or an upstream Haskell crash.</span></p>
<dl class="v3-ledger rv">{cells}</dl>
<div class="v3-grid">
<div class="v3-col rv">
<h3 class="v3-k">Median wall time, Pandoc {D.PANDOC_VERSION} to Weavon {D.WEAVON_VERSION}</h3>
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
    items = []
    for i, c in enumerate(data["cases"]):
        on = "true" if i == index else "false"
        items.append(f'<li><button type="button" role="radio" aria-checked="{on}" data-i="{i}"><span>{c["k"]}</span><span class="num" data-r>{fmt(c["x"], 1)}×</span></button></li>')
    times = [row[0] if row else None for row in case["r"]]
    longest = max(t for t in times if t is not None)
    lanes = []
    for (key, flag), tool, value in zip(LANES, data["tools"], times):
        klass = "lane" + (f" {flag}" if flag else "") + (" na" if value is None else " done")
        scale = "0" if value is None else f"{max(0.008, value / longest):.4f}"
        shown = "n/a" if value is None else f"{fmt(value, 2)} ms"
        lanes.append(
            f'<div class="{klass}"><div class="nm">{key}<small class="num">{tool["v"]}</small></div>'
            f'<div class="track"><span class="lbar" style="transform:scaleX({scale})"></span></div><div class="val num">{shown}</div></div>'
        )
    metric = tab_buttons([("time", "time", {}), ("rss", "rss", {}), ("size", "size", {})], "time", role="radio")
    side = (
        f'<div class="bench-ctrl"><span class="bench-date num">{escape(D.WALL_METHOD["date"])} · Weavon {D.WEAVON_VERSION} · Pandoc {D.PANDOC_VERSION}</span>'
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
<div class="readout"><b class="num" id="ro">{fmt(case["x"], 1)}×</b><span id="roLbl">faster than pandoc</span></div>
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
    pipe = (
        '<svg class="pipe" id="pipe" viewBox="0 0 640 72" preserveAspectRatio="xMidYMid meet" aria-hidden="true">'
        '<g class="node" id="nIn"><path class="ink-s" d="M111 12h12l7 7v19h-19z"/><path class="ink-s" d="M123 12v7h7M115 25h10M115 31h8"/></g>'
        '<text x="120" y="60" text-anchor="middle">in</text><path class="ink-h" d="M150 25H286"/><path class="ink-s" d="M281 20l6 5-6 5"/>'
        '<g class="node" id="nAst"><path class="ink-s" d="M320 15v6M320 21l-11 11M320 21l11 11"/><circle class="ink-f" cx="320" cy="13" r="4.5"/>'
        '<circle class="paper-f" cx="309" cy="34" r="4.5"/><circle class="ink-f" cx="331" cy="34" r="4.5"/></g>'
        '<text x="320" y="60" text-anchor="middle">AST</text><path class="ink-h" d="M354 25H486"/><path class="ink-s" d="M481 20l6 5-6 5"/>'
        '<g class="node" id="nOut"><path class="ink-s" d="M509 12h22v26h-22z"/><path class="ink-f" d="M509 12h22v6h-22z"/><path class="ink-s" d="M513 25h14M513 31h10"/></g>'
        '<text x="520" y="60" text-anchor="middle">out</text><g id="pipeFx"></g></svg>'
    )
    return f"""<section class="sec" id="try" aria-labelledby="try-h">
<span id="workbench" class="sr-only" aria-hidden="true"></span>
<div class="hw">
{sec_head("try", "try")}
<div class="frame rv">
<div class="tabs" role="tablist" aria-label="Examples" id="tryTabs">{buttons}</div>
{pipe}
{"".join(panels)}
<div class="cmd"><span class="ps" aria-hidden="true">$</span><code id="tryCmd">weavon in.md -o out.html</code>{copy_button("tryCmd", "Copy command")}</div>
</div>
</div>
</section>"""


# --------------------------------------------------------------------------
# Spec


DIORAMA = """<svg class="dio" id="dio" viewBox="0 0 440 440">
<defs><clipPath id="planetClip"><circle cx="220" cy="190" r="46"/></clipPath><clipPath id="slotClip"><rect x="100" y="20" width="240" height="248"/></clipPath></defs>
<circle class="d-hair" cx="220" cy="196" r="170" stroke-dasharray="1 5"/>
<g class="reg"><circle cx="24" cy="24" r="6"/><path d="M12 24h24M24 12v24"/><circle cx="416" cy="24" r="6"/><path d="M404 24h24M416 12v24"/></g>
<path class="ink-h" d="M16 386H424"/><path class="ink-h" id="dioTicks" d=""/>
<g class="dio-axis-marks" aria-hidden="true"><path class="ink-h" d="M220 378v16M96 382v8M158 382v8M282 382v8M344 382v8"/><path class="d-k" d="M220 382 224 386 220 390 216 386Z"/></g>
<g class="vg on" data-s="0"><circle class="d-ht" cx="306" cy="100" r="42"/><path class="d-hair dr" pathLength="1" d="M57.4 167.4A230 230 0 0 1 382.6 167.4M61.6 171.6L53.1 163.1M378.4 171.6L386.9 163.1M220 106V94"/><g id="fan">FAN</g></g>
<g class="vg" data-s="1"><circle class="d-ht" cx="128" cy="270" r="40"/><path class="d-pg" d="M150 150H272L290 168V306H150Z"/><path class="d-kl" d="M272 150V168H290Z"/><path class="d-ln2" d="M168 178H238M168 192H262M168 206H222"/>
<g id="imprint"><circle class="d-ln imp" pathLength="1" cx="220" cy="250" r="27"/><path class="d-ln imp imp-eq" pathLength="1" d="M208 244H232M208 256H232"/></g>
<text class="lbl" id="pct" x="220" y="294">PCT</text><ellipse class="d-ht" id="stampSh" cx="220" cy="252" rx="38" ry="8"/>
<g id="stamp"><circle class="d-k" cx="220" cy="98" r="13"/><rect class="d-k" x="214" y="104" width="12" height="28" rx="3"/><rect class="d-k" x="186" y="128" width="68" height="20" rx="5"/><rect class="d-pg" x="190" y="148" width="60" height="8" rx="2"/><path class="d-sp" d="M196 138H244"/></g></g>
<g class="vg" data-s="2"><path class="d-hair d-dash" d="M96 190A124 34 0 0 1 344 190" transform="rotate(-12 220 190)"/><g id="orbBack"></g><circle class="d-pg planet" cx="220" cy="190" r="46"/>
<g clip-path="url(#planetClip)"><circle class="d-ht" cx="250" cy="210" r="48"/><path class="d-hair" d="M172 176Q220 162 268 176M174 206Q220 218 266 206"/></g>
<path class="d-ln orbit" d="M96 190A124 34 0 0 0 344 190" transform="rotate(-12 220 190)"/><g id="orbFront"><text class="brace" id="braceL">{</text><text class="brace" id="braceR">}</text></g>
<path class="ink-s twinkle" d="M84 104v12M78 110h12"/><path class="ink-s twinkle tw2" d="M356 268v10M351 273h10"/><path class="ink-s twinkle tw3" d="M330 84v8M326 88h8"/></g>
<g class="vg" data-s="3"><g clip-path="url(#slotClip)"><g id="pressPage"><path class="d-pg" d="M168 112H252L268 128V268H168Z"/><path class="d-kl" d="M252 112V128H268Z"/><rect class="d-k" x="182" y="130" width="52" height="9" rx="1.5"/><path class="d-ln2" d="M182 152H250M182 162H238"/><path class="d-ln2" d="M182 180H212M182 190H214M182 200H208M182 210H214M182 220H200"/><rect class="d-ht framed" x="222" y="176" width="32" height="26"/><path class="d-ln2" d="M222 212H254M222 222H244"/><path class="d-ln" d="M244 248H254"/></g></g>
<rect class="d-k" x="146" y="262" width="148" height="34" rx="9"/><path class="d-sp" d="M162 268H278"/><path class="d-k" d="M156 296h22v7h-22zM262 296h22v7h-22z"/>
<g id="gearA"><circle class="d-pg gear" cx="146" cy="279" r="19"/><path class="d-ln" d="M146 264v30M131 279h30"/><circle class="d-k" cx="146" cy="279" r="3.5"/></g>
<g id="gearB"><circle class="d-pg gear" cx="294" cy="279" r="19"/><path class="d-ln" d="M294 264v30M279 279h30"/><circle class="d-k" cx="294" cy="279" r="3.5"/></g></g>
<g class="vg" data-s="4"><circle class="d-hair d-dash" cx="220" cy="196" r="66"/><circle class="d-hair dr" pathLength="1" cx="220" cy="196" r="124"/><g id="spokes">SPOKES</g><g id="packets">PACKETS</g><g id="hubNodes">NODES</g>
<circle class="d-pg hub" cx="220" cy="196" r="40"/><g class="hub-mark" transform="translate(193.8 169.3) scale(.82)">LOGO</g></g>
</svg>"""

HUB = [(99.7, 160.4, "MCP"), (146.6, 110.8, "LSP"), (220, 92, "WASM"), (293.4, 110.8, "Py"), (340.3, 160.4, "Node")]


def diorama(pct: str) -> str:
    fan = "".join(
        '<g class="card"><path class="d-pg" d="M189 118H237L251 132V206H189Z"/><path class="d-kl" d="M237 118V132H251Z"/>'
        f'<text class="lbl start" x="199" y="146">{label}</text><path class="d-ln2" d="M199 164H239M199 174H231M199 184H237M199 194H219"/></g>'
        for label in ("MD", "TEX", "DOCX", "PDF", "EPUB")
    )
    spokes, nodes, packets = [], [], []
    for x, y, label in HUB:
        dx, dy = x - 220, y - 196
        d = math.hypot(dx, dy)
        sx, sy = 220 + dx / d * 44, 196 + dy / d * 44
        spokes.append(f'<path class="d-hair d-dash" d="M{sx:.1f} {sy:.1f}L{x:g} {y:g}"/>')
        nodes.append(f'<g data-x="{x:g}" data-y="{y:g}" data-sx="{sx:.1f}" data-sy="{sy:.1f}"><rect class="d-pg" x="{x - 28:g}" y="{y - 12:g}" width="56" height="24" rx="12"/><text class="lbl" x="{x:g}" y="{y + 4:g}">{label}</text></g>')
        packets.append('<path class="d-k" d="M0-4.5 4.5 0 0 4.5-4.5 0Z" transform="scale(0)"/>')
    return (
        DIORAMA.replace("FAN", fan).replace("SPOKES", "".join(spokes)).replace("PACKETS", "".join(packets))
        .replace("NODES", "".join(nodes)).replace("LOGO", LOGO).replace("PCT", pct)
    )


def spec(facts: dict, modes: dict) -> str:
    rows = [
        ("formats", "56 native readers · 83 native writers", f'{facts["in_total"]} readers and {facts["out_total"]} writers in Pandoc {D.PANDOC_VERSION} compat mode'),
        ("parity", f'{facts["units_pass"]} / {facts["units_total"]} units', ""),
        ("filters", f'{facts["lua_equal"]} / {facts["lua_total"]} Lua 5.4', ""),
        ("pdf", "CSS Paged Media · Knuth-Plass", ""),
        ("surfaces", "Books · Diff · RAG · MCP · HTTP", ""),
    ]
    srows = "".join(
        f'<div class="srow"><span class="k">{k}</span><span class="v num">{escape(v)}</span>'
        + (f'<p class="srow-note">{escape(note)}</p>' if note else "")
        + "</div>"
        for k, v, note in rows
    )
    lines = "".join(f'<div class="mline"><code>{escape(cmd)}</code><span class="r">{escape(result)}</span></div>' for cmd, result in modes["weavon"])
    mode_seg = tab_buttons([("pandoc", "pandoc", {}), ("weavon", "weavon", {})], "weavon", role="radio")
    return f"""<section class="sec" id="spec" aria-labelledby="spec-h">
<span id="workflows" class="sr-only" aria-hidden="true"></span><span id="checked" class="sr-only" aria-hidden="true"></span>
<div class="hw">
{sec_head("spec", "spec", '<a class="link" href="./dashboard.html">Full compatibility report</a>')}
<div class="spec-grid">
<div class="spec-art" aria-hidden="true">{diorama(facts["units_pct"])}</div>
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


def home_main(facts: dict) -> str:
    cases = release_cases()
    md = cases[DEFAULT_CASE]
    modes = {
        "pandoc": [
            ["$ pandoc in.md -o out.html", f"{fmt(md['pandocMs'], 2)} ms · {md['pandocRss']:.1f} MiB"],
            ["$ pandoc in.md -o out.pdf", "needs a TeX engine"],
        ],
        "weavon": [
            ["$ weavon in.md -o out.html", f"{fmt(md['ms'], 2)} ms · {md['rss']:.1f} MiB · same bytes"],
            ["$ weavon in.md -o out.pdf", PDF_NOTE],
        ],
    }
    return "\n".join([hero(cases), v03_section(facts, cases), bench(bench_data()), try_section(), spec(facts, modes), install()])


def colophon() -> str:
    """The lead of the homepage footer: the outline wordmark fills as it scrolls in, over one ink rule."""
    return """<div class="hw colo-top">
<div class="outline" id="outline" aria-hidden="true">weavon</div>
<div class="colo-rule" id="coloGrid" aria-hidden="true"><span class="colo-reg"></span></div>
</div>"""


HOME_DOCK_ITEMS = [("hero", "weavon"), ("v03", "v0.3"), ("bench", "bench"), ("try", "try"), ("spec", "spec"), ("install", "install")]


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
