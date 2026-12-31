"""Find folders that the repository maps leave out, and links to headings that do not exist.

Rule `repo-map` finds a folder with no row in its map. A row names a folder
when the first cell of a Markdown table row holds the path of the folder, or
a path in the folder, in backticks. `AGENTS.md` maps each top-level folder and
each folder in `plugins/` and `packaging/`. `docs/README.md` maps each folder
in `tools/`.

Rule `doc-anchors` checks local Markdown headings and the file, image, and
section links in public guides and site pages. The anchor of a
heading is the GitHub anchor. It is the text in lower case, with spaces as
hyphens and no punctuation other than hyphens and underscores. A second
heading with the same text adds `-1`. A Pandoc identifier `{#id}` after a heading sets the
anchor, and an `id` or `name` attribute adds one.
"""

from __future__ import annotations

import html
import re
import tomllib
from collections import Counter
from collections.abc import Iterator
from pathlib import Path
from urllib.parse import unquote, urlsplit

PARITY_BROKEN_LINK = ("crates/weavon-c/tests/parity/notes.md", "#sumary")

MAPS = {
    "AGENTS.md": ("", "plugins/", "packaging/"),
    "docs/README.md": ("tools/",),
}

FIRST_CELL_RE = re.compile(r"^\s*\|([^|]*)\|")
BACKTICK_RE = re.compile(r"`([^`\n]+)`")
UP_PREFIX_RE = re.compile(r"^(?:\.\.?/)+")
FENCE_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})")
HEADING_RE = re.compile(r"^ {0,3}#{1,6}[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$")
PANDOC_ID_RE = re.compile(r"\{#([^\s}]+)[^}]*\}$")
ID_ATTRIBUTE_RE = re.compile(r"""(?<![\w-])(?:id|name)=["']([^"']+)["']""")
MARKUP_RE = re.compile(r"<!--.*?-->|<[^>]+>")
LINK_TEXT_RE = re.compile(r"!?\[([^\]]*)\]\([^)]*\)")
CODE_SPAN_RE = re.compile(r"(?<!`)(`+)(?!`).*?(?<!`)\1(?!`)")
LINK_TARGET_RE = re.compile(
    r"(?:\]\(\s*|^ {0,3}\[(?!\^)[^\]]+\]:\s*)(?:<([^>]+)>|((?:[^\s()]+|\([^()]*\))+))"
)
HTML_TARGET_RE = re.compile(r"""<(?:a|img|source|link|script)\s[^>]*?(?<![\w-])(?:href|src)=["']([^"']+)["']""", re.I)
URL_SCHEME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")
LINE_ANCHOR_RE = re.compile(r"L(\d+)(?:-L(\d+))?")


def folders(tracked: list[str], prefix: str) -> set[str]:
    return {
        prefix + rest.split("/", 1)[0]
        for rel in tracked
        if rel.startswith(prefix) and "/" in (rest := rel[len(prefix) :])
    }


def row_paths(text: str) -> set[str]:
    return {
        UP_PREFIX_RE.sub("", path).rstrip("/")
        for match in map(FIRST_CELL_RE.match, text.splitlines())
        if match
        for path in BACKTICK_RE.findall(match.group(1))
    }


def check_repo_map(root: Path, tracked: list[str]) -> list[str]:
    findings: list[str] = []
    for map_rel, prefixes in MAPS.items():
        map_path = root / map_rel
        named = row_paths(map_path.read_text(encoding="utf-8")) if map_path.is_file() else set()
        for prefix in prefixes:
            for folder in sorted(folders(tracked, prefix)):
                if not any(path == folder or path.startswith(folder + "/") for path in named):
                    findings.append(f"{map_rel}:1: folder `{folder}/` has no row")
    return findings


def prose_lines(text: str) -> Iterator[tuple[int, str]]:
    fence = ""
    for lineno, line in enumerate(text.splitlines(), 1):
        match = FENCE_RE.match(line)
        if fence:
            if match and match[1].startswith(fence) and not line[match.end():].strip():
                fence = ""
        elif match and (match[1].startswith("~") or "`" not in line[match.end():]):
            fence = match[1]
        else:
            yield lineno, line


def heading_anchor(text: str) -> str:
    pandoc_id = PANDOC_ID_RE.search(text)
    if pandoc_id:
        return pandoc_id.group(1)
    plain = MARKUP_RE.sub("", LINK_TEXT_RE.sub(r"\1", text)).lower()
    return "".join(char for char in plain if char.isalnum() or char in " -_").replace(" ", "-")


def page_anchors(page: Path) -> set[str]:
    anchors: set[str] = set()
    seen: Counter[str] = Counter()
    for _, line in prose_lines(page.read_text(encoding="utf-8", errors="replace")):
        heading = HEADING_RE.match(line)
        if heading:
            anchor = heading_anchor(heading.group(1))
            anchors.add(f"{anchor}-{seen[anchor]}" if seen[anchor] else anchor)
            seen[anchor] += 1
        for tag in re.findall(r"<[^>]+>", CODE_SPAN_RE.sub("", line)):
            anchors.update(ID_ATTRIBUTE_RE.findall(tag))
    return anchors


def public_page(rel: str) -> bool:
    if rel.startswith("site/"):
        return rel.endswith((".html", ".md")) or rel in {"site/llms.txt", "site/llms-full.txt"}
    return rel in {"README.md", "AGENTS.md", "CONTRIBUTING.md", "SECURITY.md", "THIRD_PARTY_NOTICES.md"} or (
        rel.endswith(".md")
        and rel.startswith((
            "docs/",
            "skills/",
            "packaging/",
            "benchmarks/",
            "bindings/",
            "plugins/",
            "docker/",
            "devcontainer-feature/",
            "packs/",
        ))
    )


def check_architecture_crates(root: Path) -> list[str]:
    manifest = root / "Cargo.toml"
    arch = root / "docs/ARCHITECTURE.md"
    if not manifest.is_file() or not arch.is_file():
        return []
    members = tomllib.loads(manifest.read_text(encoding="utf-8")).get("workspace", {}).get("members", [])
    workspace_crates = {Path(member).name for member in members}
    if not workspace_crates:
        return []
    text = arch.read_text(encoding="utf-8")
    heading = "## Workspace crates"
    start = text.find(heading)
    if start < 0:
        return ["docs/ARCHITECTURE.md:1: missing '## Workspace crates' section"]
    section_line = text.count("\n", 0, start) + 1
    end = text.find("\n## ", start + len(heading))
    section = text[start : end if end >= 0 else len(text)]
    documented: dict[str, int] = {}
    findings: list[str] = []
    for offset, line in enumerate(section.splitlines()):
        match = FIRST_CELL_RE.match(line)
        if not match:
            continue
        names = BACKTICK_RE.findall(match.group(1))
        if not names:
            continue
        crate = names[0]
        if crate in documented:
            findings.append(f"docs/ARCHITECTURE.md:{section_line + offset}: duplicate crate '{crate}' in docs/ARCHITECTURE.md")
        else:
            documented[crate] = section_line + offset
    findings += [
        f"docs/ARCHITECTURE.md:{section_line}: workspace crate '{crate}' in Cargo.toml is missing from docs/ARCHITECTURE.md"
        for crate in sorted(workspace_crates - set(documented))
    ]
    findings += [
        f"docs/ARCHITECTURE.md:{documented[crate]}: crate '{crate}' in docs/ARCHITECTURE.md is not a workspace member in Cargo.toml"
        for crate in sorted(set(documented) - workspace_crates)
    ]
    return findings


def link_targets(line: str, rel: str) -> Iterator[str]:
    if not rel.endswith(".html"):
        line = CODE_SPAN_RE.sub("", line)
        for quoted, bare in LINK_TARGET_RE.findall(line):
            yield quoted or bare
    if public_page(rel) and not (rel.startswith("docs/csl/") and 'role="doc-biblioref"' in line):
        yield from HTML_TARGET_RE.findall(line)


def check_doc_anchors(root: Path, tracked: list[str]) -> list[str]:
    findings: list[str] = []
    base = root.resolve()
    anchors: dict[Path, set[str]] = {}
    line_counts: dict[Path, int] = {}
    for rel in tracked:
        source = base / rel
        public = public_page(rel)
        if not (public or rel.endswith(".md")) or not source.is_file():
            continue
        for lineno, line in prose_lines(source.read_text(encoding="utf-8", errors="replace")):
            for target in link_targets(line, rel):
                if (rel, target) == PARITY_BROKEN_LINK:
                    continue
                site = rel.startswith("site/")
                target = html.unescape(target)
                if public and target.startswith("https://weavon.org/"):
                    site = True
                    target = target.removeprefix("https://weavon.org")
                elif public and target.startswith("https://github.com/weavon/weavon/blob/main/"):
                    site = False
                    target = target.removeprefix("https://github.com/weavon/weavon/blob/main")
                if URL_SCHEME_RE.match(target) or target.startswith("//"):
                    continue
                url = urlsplit(target)
                directory = base / "site" if site else base
                parent = directory if url.path.startswith("/") else source.parent
                page = (parent / unquote(url.path).lstrip("/") if url.path else source).resolve()
                if site and page.is_dir() and directory in (page, *page.parents):
                    page /= "index.html"
                if not page.is_relative_to(directory) or not page.exists():
                    if public:
                        findings.append(f"{rel}:{lineno}: link '{target}' has no local target")
                    continue
                anchor = unquote(url.fragment)
                if not anchor or page.suffix not in {".md", ".html"} or not page.is_file():
                    continue
                if page.suffix == ".md" and (span := LINE_ANCHOR_RE.fullmatch(anchor)):
                    if page not in line_counts:
                        line_counts[page] = len(page.read_bytes().splitlines())
                    if not 1 <= int(span[1]) <= int(span[2] or span[1]) <= line_counts[page]:
                        findings.append(f"{rel}:{lineno}: link '{target}' has no such line range")
                    continue
                if page not in anchors:
                    anchors[page] = page_anchors(page)
                if anchor not in anchors[page]:
                    findings.append(f"{rel}:{lineno}: link '{target}' names no heading in {page.relative_to(base).as_posix()}")
    return findings
