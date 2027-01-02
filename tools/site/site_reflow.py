"""The PDF editor page `site/pdf-reflow.html`.

`companions/web-reflow` is the engine. `stage_reflow.py` builds it and puts
the module and the samples into the site, and `pdf-reflow.js` runs the page.
"""

from __future__ import annotations

import base64
import hashlib
import re
from html import escape
from pathlib import Path

import icons
import site_data as D

CRATE = Path(__file__).resolve().parents[2] / "companions/web-reflow"
PAPER_URL = "https://arxiv.org/abs/2612.00515v1"
CC_BY_URL = "https://creativecommons.org/licenses/by/4.0/"
NOTICES_URL = f"{D.REPO_URL}/blob/main/THIRD_PARTY_NOTICES.md"

PAGE = {
    "title": "Edit a PDF in your browser with Weavon",
    "description": "Open a PDF, change its text, and watch the page reflow as you type. Save a new PDF or Word file. The editor runs on your device and uploads nothing.",
    "h1": "Edit a PDF in your browser",
    "crumb": "PDF editor",
    "graph": ["WebApplication", "BreadcrumbList"],
    "scripts": ["pdf-reflow.js"],
    "styles": ("styles.css", "pdf-reflow.css"),
    "og_type": "website",
    "body_class": "tool-page",
}


def content_policy(inline_script: str) -> str:
    """The policy of the page. Blob workers get it too, so a document cannot reach the network."""
    body = re.fullmatch(r"<script>(.*)</script>", inline_script, re.DOTALL)
    digest = hashlib.sha256(body[1].encode()).digest()
    return "; ".join([
        "default-src 'none'",
        f"script-src 'self' 'wasm-unsafe-eval' 'sha256-{base64.b64encode(digest).decode()}'",
        "worker-src 'self' blob:",
        "connect-src 'none'",
        "style-src 'self'",
        "img-src 'self' data:",
        "font-src 'self'",
        "manifest-src 'self'",
        "object-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
    ])


def lines(x: int, width: int, *rows: int) -> str:
    return "".join(f"M{x} {y}h{width}" for y in rows)


def sketch(body: str) -> str:
    return f'<svg viewBox="0 0 62 80" width="62" height="80" aria-hidden="true"><path class="rf-sheet" d="M.5.5h61v79H.5z"/>{body}</svg>'


SAMPLES = [
    ("agreement", "Service agreement", "A table of fees and terms",
     f'<path d="M8 10h34" stroke-width="3"/><path d="{lines(8, 46, 19, 23)}{lines(8, 46, 56, 60, 64)}"/><path d="M8 30h46v18H8zM8 36h46M8 42h46M24 30v18M39 30v18"/>'),
    ("resume", "Résumé", "Headings and experience",
     f'<path d="M8 10h22" stroke-width="3"/><path d="{lines(8, 46, 17)}{lines(8, 46, 32, 36, 40)}{lines(8, 46, 55, 59, 63)}"/><path d="M8 26h16M8 49h20" stroke-width="2"/>'),
    ("paper", "Research paper", "Two columns with equations",
     f'<path d="M14 9h34" stroke-width="3"/><path d="{lines(8, 21, 18, 22, 26, 30, 34, 50, 54, 58, 62, 66)}{lines(33, 21, 18, 22, 26, 42, 46, 50, 54, 58, 62)}"/><path d="M12 42h13M37 34h13" stroke-width="2"/>'),
]

DROP_ART = (
    '<svg viewBox="0 0 172 122" width="172" height="122" aria-hidden="true">'
    '<path class="rf-sheet" d="M14 22l62-13 21 97-62 13z"/><path d="M27 34l42-9M29 44l42-9M31 54l30-6M36 74l42-9M38 84l34-7"/>'
    '<path class="rf-sheet" d="M70 9h72v104H70z"/><path d="M80 24h34" stroke-width="4"/><path d="M80 37h52M80 46h40M80 72h52M80 81h46M80 90h52M80 99h30"/>'
    '<path d="M80 59h38" stroke-width="3"/><path class="rf-caret" d="M124 51v16"/></svg>'
)


def reflow_main() -> str:
    samples = "".join(
        f'<li><button type="button" class="rf-sample" data-sample="{name}" disabled>{sketch(art)}'
        f"<span>{title}<small>{detail}</small></span></button></li>"
        for name, title, detail, art in SAMPLES
    )
    licence = (CRATE / "fonts/LICENSE_DEJAVU").read_text(encoding="utf-8").strip()
    back = icons.icon("chevron", "icon rf-back")
    forward = icons.icon("chevron", "icon")
    return f"""<div id="rf-app">
<div id="rf-landing">
<header class="container studio-head">
<h1 class="studio-h1">{PAGE["h1"]}</h1>
<p class="rf-intro">Change a paragraph, a heading, or a table cell. The page reflows as you type, and you save the result as a PDF or a Word file.</p>
</header>
<noscript><div class="container"><p class="noscript-note">The PDF editor needs JavaScript and WebAssembly. <a href="./pdf-to-markdown-rust.html">Use Weavon on the command line</a> to read a PDF without a browser.</p></div></noscript>
<div class="container">
<button type="button" id="rf-choose" class="rf-drop">{DROP_ART}<strong>Open or drop a PDF</strong><span class="button">Choose a file</span><small>Up to 32 MiB</small></button>
<input type="file" id="rf-file" accept="application/pdf,.pdf" aria-label="PDF file" hidden>
<p id="rf-status" class="tool-status" role="status" data-state="loading">Loading the editor</p>
<h2 class="rf-h2">Or try a sample</h2>
<ul class="rf-samples">{samples}</ul>
<ul class="features rf-facts">
<li><h3>Your file stays on this device</h3><p>The code that reads your file cannot make network requests. When the editor is ready, it also works offline.</p></li>
<li><h3>It rebuilds the text, not the picture</h3><p>The editor finds paragraphs, headings, tables, and formulas, then sets them again with its own fonts. It leaves out images and drawings.</p></li>
<li><h3>Check the copy before you share it</h3><p>The editor shows how much of the text a second reading confirmed. Keep the original file and compare columns, symbols, and equations.</p></li>
</ul>
<details class="fold rf-sources"><summary>Limits, sources, and licences</summary>
<ul class="caveats">
<li>A file can have up to 1,024 pages. Scanned pages need OCR first, because they hold no text.</li>
<li>Chinese, Japanese, and Korean text in a saved PDF uses the fonts of the PDF reader. A character that no font covers, such as a Thai letter, appears as a square.</li>
<li>The research sample is <a href="{PAPER_URL}">Internal Josephson effect in gravitational atoms</a> by Wen-Yuan Ai, used unchanged under <a href="{CC_BY_URL}">CC BY 4.0</a>.</li>
<li>The editor uses Arimo under Apache-2.0 and DejaVu Sans under the licence below. The <a href="{NOTICES_URL}">third-party notices</a> list all sources.</li>
</ul>
<pre class="rf-licence" tabindex="0" aria-label="DejaVu Sans licence">{escape(licence, quote=False)}</pre>
</details>
</div>
</div>
<section id="rf-workspace" class="rf-tool" aria-label="PDF editor" hidden>
<header class="rf-bar">
<h2 id="rf-filename" aria-level="1"></h2>
<button type="button" id="rf-replace" class="pane-button">Open another</button>
<button type="button" id="rf-close" class="pane-button">Close</button>
</header>
<div class="rf-body">
<div class="rf-editor">
<details id="rf-confidence" class="fold"><summary id="rf-badge"></summary><p id="rf-explain"></p></details>
<div class="rf-step"><label id="rf-label" for="rf-text"></label><span id="rf-position" aria-live="polite"></span>
<button type="button" id="rf-earlier" class="icon-btn" aria-label="Previous block">{back}</button><button type="button" id="rf-later" class="icon-btn" aria-label="Next block">{forward}</button></div>
<textarea id="rf-text" rows="7" spellcheck="false" dir="auto" aria-describedby="rf-held"></textarea>
<p id="rf-held" class="rf-warning" aria-live="polite" hidden></p>
<p id="rf-lost" class="rf-warning" aria-live="polite" hidden></p>
<p id="rf-face" class="rf-note"></p>
<div class="rf-actions"><button type="button" id="rf-undo" class="rf-quiet">Undo</button><button type="button" id="rf-redo" class="rf-quiet">Redo</button><button type="button" id="rf-pdf" class="button">Save PDF</button><button type="button" id="rf-docx" class="button">Save DOCX</button></div>
<p class="rf-note">Select text on the page to edit it here. Your changes stay in this tab until you save a copy.</p>
</div>
<div class="rf-desk">
<nav aria-label="Page controls">
<button type="button" id="rf-prev" class="icon-btn" aria-label="Previous page">{back}</button><span id="rf-page" aria-live="polite"></span><button type="button" id="rf-next" class="icon-btn" aria-label="Next page">{forward}</button>
<button type="button" id="rf-zoom" class="pane-button">Zoom in</button>
</nav>
<div id="rf-scroll"><div id="rf-holder"><div id="rf-paper" role="group" aria-label="Reflowed page"></div></div></div>
</div>
</div>
</section>
<div id="rf-notice" role="status" aria-live="polite" hidden></div>
<div id="rf-veil" hidden>Drop your PDF to open it</div>
</div>"""
