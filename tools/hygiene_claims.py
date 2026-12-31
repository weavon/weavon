"""Find text that the code or the build contradicts.

Rule `default-features` reads the `default` features of `crates/weavon-cli/Cargo.toml`. It finds a
sentence in `README.md`, `changelog.d/`, `docs/` or `site/` that tells the reader to build with one
of these features, or that puts a command behind one, for example "Build with `--features index`".
A sentence that also says "default build", "by default" or `--no-default-features` tells about a build
without the feature, so the rule accepts it.

Rule `inventory-claims` compares the documents with the files that declare each interface.

- The C ABI section of `docs/ARCHITECTURE.md` names each function of `crates/weavon-c/include/weavon.h`, and no other.
- The WebAssembly section of `site/llms-full.txt` names each method of the `WeavonWasm` class of
  `crates/weavon-wasm/js/weavon.d.ts`.
- The VS Code card of `site/install.html` names `weavon lsp` only when `plugins/vscode/extension.js` runs `lsp`.
- No file holds a text of `STALE_CLAIMS`.
"""

from __future__ import annotations

import fnmatch
import html
import re
import tomllib
from collections.abc import Iterator
from pathlib import Path

from api_inventory import C_HEADER, WASM_TYPES, c_abi_functions, wasm_operations

CLI_MANIFEST = "crates/weavon-cli/Cargo.toml"
# In `fnmatch`, `*` also matches `/`, so `docs/*.md` takes the documents of each folder of docs/.
FEATURE_DOCS = ("README.md", "changelog.d/*.md", "docs/*.md", "site/*.html", "site/*.txt")
DEFAULT_BUILD_RE = re.compile(r"default build|--no-default-features|by default", re.IGNORECASE)
TAG_RE = re.compile(r"<[^>]+>")
PARAGRAPH_RE = re.compile(r"(?:[^\n]*\S[^\n]*\n?)+")
SENTENCE_END_RE = re.compile(r"(?<=[.!?])\s+(?=[A-Z`<])")

ARCHITECTURE = "docs/ARCHITECTURE.md"
LLMS_FULL = "site/llms-full.txt"
INSTALL_PAGE = "site/install.html"
VSCODE_EXTENSION = "plugins/vscode/extension.js"
VSCODE_CARD_RE = re.compile(r'<article class="install-card" id="vscode">.*?</article>', re.DOTALL)
VSCODE_LSP_RE = re.compile(r"""["']lsp["']""")
C_NAME_RE = re.compile(r"`(weavon_[a-z0-9_]+)`")
CODE_NAME_RE = re.compile(r"`(\w+)`")
PUBLISH_WORKFLOW = ".github/workflows/publish.yml"
PYO3_PUBLISH_RE = re.compile(r"""WEAVON_PYTHON_NATIVE\s*:\s*["']?1["']?|\bmaturin\b""")
PYPI_STALE_WHEEL_RE = re.compile(
    r"\bctypes\s+wheels?\b|\boptional\s+(?:source\s+)?PyO3\b"
    r"|\bPyO3\s+(?:bindings?|module|extension)\s+(?:build|builds)\s+from\s+source\b"
    r"|\blibweavon_c`?\s+wheel\s*\(`?ctypes`?\)"
    r"|\bPyPI\s+wheel\s+calls\s+`?libweavon_c`?\s+through\s+`?ctypes`?",
    re.IGNORECASE,
)
PYPI_WHEEL_FILES = (
    "README.md",
    "bindings/python/README.md",
    "docs/*.md",
    "tools/site/*.py",
    "site/*.html",
    "site/*.txt",
)
SDK_PARITY_FILES = (
    "bindings/python/README.md",
    "bindings/node/README.md",
    "site/pandoc-python-node-bindings.html",
    "site/pandoc-wasm-browser.html",
)
BYTE_IDENTICAL_RE = re.compile(r"\bbyte-identical\b", re.IGNORECASE)

STALE_CLAIMS = (
    ("docs/NATIVE_FEATURES.md", "have no address yet", "slides have `pN/bM` addresses and spreadsheets have `SHEET/CELL:CELL`"),
    ("docs/ADR.md", "Unsupported diagram classes (including `pikchr`)", "`x_diagrams` renders `pikchr` in pure Rust"),
)


def default_features(root: Path) -> list[str]:
    manifest = root / CLI_MANIFEST
    if not manifest.is_file():
        return []
    return tomllib.loads(manifest.read_text(encoding="utf-8"))["features"]["default"]


def opt_in_re(features: list[str]) -> re.Pattern[str]:
    names = "|".join(re.escape(feature) for feature in features)
    quote = r"[`'\"]?"
    return re.compile(
        rf"--features[ =]+{quote}[\w,-]*?(?<![\w-])(?:{names})(?![\w-])"
        rf"|\b(?:behind|needs?|requires?|with) the {quote}(?:{names}){quote} (?:Cargo )?feature\b",
        re.IGNORECASE,
    )


def paragraph_sentences(text: str) -> Iterator[tuple[int, str]]:
    for paragraph in PARAGRAPH_RE.finditer(text):
        line = text.count("\n", 0, paragraph.start()) + 1
        flat = html.unescape(" ".join(TAG_RE.sub("", paragraph.group(0)).split()))
        for sentence in SENTENCE_END_RE.split(flat):
            yield line, sentence


def check_default_features(root: Path, tracked: list[str]) -> list[str]:
    features = default_features(root)
    if not features:
        return []
    opt_in = opt_in_re(features)
    findings: list[str] = []
    for rel in tracked:
        if not any(fnmatch.fnmatchcase(rel, pattern) for pattern in FEATURE_DOCS):
            continue
        path = root / rel
        if not path.is_file():
            continue
        for paragraph_line, sentence in paragraph_sentences(path.read_text(encoding="utf-8", errors="replace")):
            match = opt_in.search(sentence)
            if match and not DEFAULT_BUILD_RE.search(sentence):
                findings.append(
                    f"{rel}:{paragraph_line}: '{match.group(0)}' tells the reader to opt in to a feature of the default build "
                    f"({', '.join(features)})"
                )
    return findings


def section(root: Path, rel: str, heading: str) -> tuple[int, str]:
    path = root / rel
    text = path.read_text(encoding="utf-8") if path.is_file() else ""
    start = text.find(heading + "\n")
    if start < 0:
        return 1, ""
    level = heading.split(" ", 1)[0]
    end = text.find(f"\n{level} ", start + len(heading))
    return text.count("\n", 0, start) + 1, text[start : end if end >= 0 else len(text)]


def _non_history_lines(text: str) -> Iterator[tuple[int, str]]:
    in_history = False
    for lineno, line in enumerate(text.splitlines(), 1):
        if "facts:history-start" in line:
            in_history = True
        if not in_history and "<!-- history -->" not in line and 'id="bench-v02-v03-changes"' not in line:
            yield lineno, line
        if "facts:history-end" in line:
            in_history = False


def check_pypi_wheel_claims(root: Path) -> list[str]:
    workflow = root / PUBLISH_WORKFLOW
    if not workflow.is_file() or not PYO3_PUBLISH_RE.search(workflow.read_text(encoding="utf-8")):
        return []
    findings: list[str] = []
    candidates: list[str] = []
    for pattern in PYPI_WHEEL_FILES:
        if "*" not in pattern:
            if (root / pattern).is_file():
                candidates.append(pattern)
        else:
            parent_str, suffix = pattern.split("/*", 1)
            parent = root / parent_str
            if parent.is_dir():
                for path in sorted(parent.rglob(f"*{suffix}")):
                    if path.is_file():
                        candidates.append(path.relative_to(root).as_posix())
    for rel in sorted(set(candidates)):
        text = (root / rel).read_text(encoding="utf-8", errors="replace")
        for lineno, line in _non_history_lines(text):
            match = PYPI_STALE_WHEEL_RE.search(line)
            if match:
                findings.append(
                    f"{rel}:{lineno}: '{match.group(0)}' contradicts {PUBLISH_WORKFLOW} which builds native PyO3 wheels"
                )
    return findings


def check_sdk_parity_claims(root: Path) -> list[str]:
    findings: list[str] = []
    for rel in SDK_PARITY_FILES:
        path = root / rel
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for paragraph in PARAGRAPH_RE.finditer(text):
            flat = html.unescape(" ".join(TAG_RE.sub(" ", paragraph.group(0)).split()))
            if BYTE_IDENTICAL_RE.search(flat) and "docs/ISSUES.md" not in flat:
                line = text.count("\n", 0, paragraph.start()) + 1
                findings.append(
                    f"{rel}:{line}: unqualified 'byte-identical' SDK claim; qualify text, structured data, and archive parity and cite docs/ISSUES.md"
                )
    return findings


def check_inventory_claims(root: Path) -> list[str]:
    findings: list[str] = []

    if (root / C_HEADER).is_file():
        line, text = section(root, ARCHITECTURE, "## C ABI")
        declared, named = c_abi_functions(root), set(C_NAME_RE.findall(text))
        findings += [f"{ARCHITECTURE}:{line}: the C ABI section does not name {name} of {C_HEADER}" for name in declared if name not in named]
        findings += [f"{ARCHITECTURE}:{line}: the C ABI section names {name}, which {C_HEADER} does not declare" for name in sorted(named - set(declared))]

    if (root / WASM_TYPES).is_file():
        line, text = section(root, LLMS_FULL, "## WebAssembly")
        named = set(CODE_NAME_RE.findall(text))
        findings += [f"{LLMS_FULL}:{line}: the WebAssembly section does not name {name} of {WASM_TYPES}" for name in wasm_operations(root) if name not in named]

    extension, page = root / VSCODE_EXTENSION, root / INSTALL_PAGE
    if extension.is_file() and page.is_file() and not VSCODE_LSP_RE.search(extension.read_text(encoding="utf-8")):
        text = page.read_text(encoding="utf-8")
        card = VSCODE_CARD_RE.search(text)
        if card and "weavon lsp" in card.group(0):
            line = text.count("\n", 0, card.start()) + 1
            findings.append(f"{INSTALL_PAGE}:{line}: the VS Code card names weavon lsp, which {VSCODE_EXTENSION} never runs")

    for rel, claim, fact in STALE_CLAIMS:
        path = root / rel
        text = path.read_text(encoding="utf-8") if path.is_file() else ""
        if (position := text.find(claim)) >= 0:
            line = text.count("\n", 0, position) + 1
            findings.append(f"{rel}:{line}: '{claim}' is stale. Now {fact}")

    findings += check_pypi_wheel_claims(root)
    findings += check_sdk_parity_claims(root)
    return findings
