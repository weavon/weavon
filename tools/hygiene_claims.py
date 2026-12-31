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
WHEEL_JOBS = ("build-python-wheels", "build-python-wheels-linux")
PYO3_ENV_RE = re.compile(r"""WEAVON_PYTHON_NATIVE\s*:\s*["']?([^"'#\s]+)["']?""")
PYO3_PUBLISH_RE = re.compile(r"""WEAVON_PYTHON_NATIVE\s*:\s*["']?(?:1|true|yes)["']?|\bmaturin\b""", re.I)
PYPI_STALE_WHEEL_RE = re.compile(
    r"\bctypes\s+wheels?\b|\boptional\s+(?:source\s+)?PyO3\b"
    r"|\bPyO3\s+(?:bindings?|module|extension)\s+(?:build|builds)\s+from\s+source\b"
    r"|\blibweavon_c\s+wheel\s*\(ctypes\)"
    r"|\bPyPI\s+wheel\s+calls\s+libweavon_c\s+through\s+ctypes\b",
    re.IGNORECASE,
)
PYPI_NATIVE_WHEEL_RE = re.compile(
    r"\bwheels\s+for\s+macOS,\s*Linux\s+and\s+Windows\s+have\s+the\s+native\s+extension\b"
    r"|\bPrebuilt\s+Python\s+PyO3\s+wheels?\b"
    r"|\bprebuilt\s+(?:Python\s+)?wheels\s+(?:bundle|with)\s+the\s+native\s+PyO3\s+extension\b"
    r"|\bnative\s+PyO3\s+wheels?\b"
    r"|\bwheels\s+bundle\s+weavon\._native\b",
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
BYTE_IDENTICAL_RE = re.compile(
    r"\b(?:byte[- ]identical|byte[- ]for[- ]byte|exact bytes)\b",
    re.IGNORECASE,
)
SDK_TEXT_SCOPE_RE = re.compile(r"\btext\b", re.IGNORECASE)
SDK_BLANKET_PARITY_RE = re.compile(
    r"\b(?:all|every)\s+(?:outputs?|formats?|conversions?)\b"
    r"|\bincluding\s+(?:(?:text|structured|packaged)\s+and\s+)?(?:packaged\s+)?(?:archives?|zips?)\b"
    r"|\b(?:text\s+and\s+(?:packaged\s+)?archives?|archives?\s+and\s+text)\b[^.;]*\b(?:byte[- ]identical|byte[- ]for[- ]byte|exact bytes)\b"
    r"|\b(?:archives?|zips?)\s+(?:are|is|match(?:es)?)\s+(?:byte[- ]identical|byte[- ]for[- ]byte|exact bytes)\b",
    re.IGNORECASE,
)
SDK_QUALIFICATION_RE = re.compile(
    r"\b(?:"
    r"(?:by|match(?:es)?\s+by|compar(?:e|ed|ing)\s+by)\s+(?:parsed\s+|archive\s+)?contents?"
    r"|archive\s+(?:contents?|differences?|entries|members)"
    r"|(?:independent\s+of|regardless\s+of)\s+key\s+order"
    r"|parsed\s+content"
    r"|rather\s+than\s+(?:raw\s+)?zip\s+byte"
    r"|not\s+(?:raw\s+)?zip\s+bytes?"
    r"|except\s+(?:for\s+)?(?:structured|archives?|zip)"
    r")\b",
    re.IGNORECASE,
)
SDK_CLAUSE_SPLIT_RE = re.compile(r"[;!?]+|\.(?:\s+|$)")
HTML_BLOCK_RE = re.compile(
    r"<(p|dd|li|td|th|h[1-6]|figcaption)\b[^>]*>.*?</\1>",
    re.IGNORECASE | re.DOTALL,
)
MD_LIST_ITEM_RE = re.compile(r"^\s*(?:[-*+]|\d+\.)\s+")
INLINE_STRIP_RE = re.compile(r"[`*_]+")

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


def _wheel_job_states(workflow_text: str) -> tuple[dict[str, tuple[bool, int]], list[str]]:
    job_states: dict[str, tuple[bool, int]] = {}
    current_job: str | None = None
    for lineno, line in enumerate(workflow_text.splitlines(), 1):
        job_match = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if job_match:
            name = job_match.group(1)
            current_job = name if name in WHEEL_JOBS else None
            if current_job is not None:
                job_states.setdefault(current_job, (False, lineno))
            continue
        if current_job is not None:
            env_match = PYO3_ENV_RE.search(line)
            if env_match:
                val = env_match.group(1).strip().lower()
                enabled = val in {"1", "true", "yes"}
                job_states[current_job] = (enabled, lineno)
            elif re.search(r"\bmaturin\b", line):
                job_states[current_job] = (True, lineno)
    if not job_states:
        env_match = PYO3_ENV_RE.search(workflow_text)
        if env_match:
            enabled = env_match.group(1).strip().lower() in {"1", "true", "yes"}
            line = workflow_text.count("\n", 0, env_match.start()) + 1
            return {"default": (enabled, line)}, []
        if PYO3_PUBLISH_RE.search(workflow_text):
            return {"default": (True, 1)}, []
        return {}, []
    problems: list[str] = []
    values = {state for state, _ in job_states.values()}
    if len(values) > 1:
        line = min(lineno for _, lineno in job_states.values())
        problems.append(
            f"{PUBLISH_WORKFLOW}:{line}: Python wheel jobs disagree on WEAVON_PYTHON_NATIVE"
        )
    return job_states, problems


def check_pypi_wheel_claims(root: Path) -> list[str]:
    workflow = root / PUBLISH_WORKFLOW
    if not workflow.is_file():
        return []
    job_states, findings = _wheel_job_states(workflow.read_text(encoding="utf-8"))
    if not job_states:
        return []
    native_enabled = all(state for state, _ in job_states.values())
    pattern = PYPI_STALE_WHEEL_RE if native_enabled else PYPI_NATIVE_WHEEL_RE
    reason = (
        f"contradicts {PUBLISH_WORKFLOW} which builds native PyO3 wheels"
        if native_enabled
        else f"contradicts {PUBLISH_WORKFLOW} which disables native PyO3 wheels"
    )
    candidates: list[str] = []
    for file_pattern in PYPI_WHEEL_FILES:
        if "*" not in file_pattern:
            if (root / file_pattern).is_file():
                candidates.append(file_pattern)
        else:
            parent_str, suffix = file_pattern.split("/*", 1)
            parent = root / parent_str
            if parent.is_dir():
                for path in sorted(parent.rglob(f"*{suffix}")):
                    if path.is_file():
                        candidates.append(path.relative_to(root).as_posix())
    for rel in sorted(set(candidates)):
        text = (root / rel).read_text(encoding="utf-8", errors="replace")
        for lineno, line in _non_history_lines(text):
            plain = html.unescape(TAG_RE.sub("", line))
            plain = INLINE_STRIP_RE.sub("", plain)
            match = pattern.search(plain)
            if match:
                findings.append(f"{rel}:{lineno}: '{match.group(0)}' {reason}")
    return findings


def _sdk_blocks(rel: str, text: str) -> Iterator[tuple[int, str]]:
    if rel.endswith(".html"):
        matches = list(HTML_BLOCK_RE.finditer(text))
        if matches:
            for block in matches:
                line = text.count("\n", 0, block.start()) + 1
                flat = html.unescape(" ".join(TAG_RE.sub(" ", block.group(0)).split()))
                yield line, flat
            return
    for paragraph in PARAGRAPH_RE.finditer(text):
        start_line = text.count("\n", 0, paragraph.start()) + 1
        lines = paragraph.group(0).splitlines()
        if rel.endswith(".md") and any(MD_LIST_ITEM_RE.match(item) for item in lines):
            buf_start = start_line
            buf: list[str] = []
            for idx, item in enumerate(lines):
                if MD_LIST_ITEM_RE.match(item) and buf:
                    flat = html.unescape(" ".join(TAG_RE.sub(" ", " ".join(buf)).split()))
                    yield buf_start, flat
                    buf_start = start_line + idx
                    buf = [item]
                else:
                    if not buf:
                        buf_start = start_line + idx
                    buf.append(item)
            if buf:
                flat = html.unescape(" ".join(TAG_RE.sub(" ", " ".join(buf)).split()))
                yield buf_start, flat
            continue
        flat = html.unescape(" ".join(TAG_RE.sub(" ", paragraph.group(0)).split()))
        yield start_line, flat


def _sdk_parity_is_qualified(flat: str) -> bool:
    if "docs/ISSUES.md" not in flat:
        return False
    if SDK_BLANKET_PARITY_RE.search(flat):
        return False
    if not SDK_QUALIFICATION_RE.search(flat):
        return False
    for clause in SDK_CLAUSE_SPLIT_RE.split(flat):
        if BYTE_IDENTICAL_RE.search(clause) and not SDK_TEXT_SCOPE_RE.search(clause):
            return False
    return True


def check_sdk_parity_claims(root: Path) -> list[str]:
    findings: list[str] = []
    for rel in SDK_PARITY_FILES:
        path = root / rel
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for line, flat in _sdk_blocks(rel, text):
            if BYTE_IDENTICAL_RE.search(flat) and not _sdk_parity_is_qualified(flat):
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
