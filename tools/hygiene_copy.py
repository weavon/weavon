"""Check public wording, release references and Weavon command examples without a build."""

from __future__ import annotations

import html
import json
import re
import shlex
import tomllib
from collections.abc import Iterator
from html.parser import HTMLParser
from pathlib import Path

from hygiene_docs import public_page
from markdown_code import scan_markdown_code

BANNED = re.compile(
    r"\b(?:print-grade|hardened|ergonomics?|fidelity|world-class|battle-tested|leverage|"
    r"utilize|seamlessly|delve|showcase|underscore|pivotal|crucial|vibrant|landscape|"
    r"paradigm|substrate|flywheel)\b", re.I,
)
OVERCLAIM = re.compile(r"\b(?:100/100|fidelity_score|zero leaks|0 leaks|leak-free|no leaks)\b", re.I)
OVERCLAIM_DENIAL = re.compile(
    r"\b(?:not|never|no|without|cannot|can't|rather than|instead of)\s+"
    r"(?:(?:promise|guarantee|claim|assure|ensure|mean|imply)s?\s+)?$",
    re.I,
)
LOSSLESS_OFFICE = re.compile(
    r"\blossless\s+(?:DOCX|XLSX|PPTX|Office|Word|Excel|PowerPoint|round-trip|"
    r"conversion\s+(?:of|to|for|from)\s+(?:DOCX|XLSX|PPTX|Office|Word|Excel|PowerPoint))\b",
    re.I,
)
LOSSLESS_NEXT_WORD = re.compile(r"^(DOCX|XLSX|PPTX|Office|Word|Excel|PowerPoint|round-trip)\b", re.I)
FUTURE_TARGET = re.compile(r"\bby v?(\d+\.\d+\.\d+)\b", re.I)
INLINE_MARKUP_RE = re.compile(r"[`*_]+")
FACT_COMMENT_RE = re.compile(r"<!--\s*/?fact(?::[A-Za-z0-9_.-]+)?\s*-->")
JSONLD_SKIP_KEYS = frozenset({"@context", "@type"})
SITE_RELEASE = re.compile(r"\brelease\s+v?(\d+\.\d+\.\d+)\b", re.I)
HISTORICAL_RELEASE = re.compile(r'historical\s+release|preserves\s+the\s+release|id="bench-release|href="#release"', re.I)
RELEASE = re.compile(
    r"\b(?:Weavon (?:version )?v?|weavon(?:==|@)|weavon/weavon@v|ghcr\.io/weavon/weavon:v?|"
    r"weavon/weavon/releases/(?:tag|download)/v|rev:\s*v|gh release download v|"
    r"packaging/update_manifests\.py v)(\d+\.\d+\.\d+)\b", re.I,
)
ORACLE = re.compile(r"\bPandoc ([1-9]\.\d+(?:\.\d+)?)\b(?! (?:ms|s|and later|or (?:earlier|older)))", re.I)
CRATES = re.compile(r"\b(\d+) workspace crates\b|\b(?:workspace|Weavon) (?:has|contains) (\d+) crates\b", re.I)
FLAG_TOKEN = re.compile(r"^(--[a-z][a-z0-9-]*|-[a-zA-Z])(?:=|$)")
EXAMPLE = re.compile(r"(?:^\s*(?:\$ )?|`|<code(?:\s[^>]*)?>)weavon\s+([^`<>|;\n]+)")
SITE_OPTION = re.compile(r"(?:<code(?:\s[^>]*)?>|`)(--[a-z][a-z0-9-]*)(?=\s|=|`|</code>)")
HELP = "crates/weavon-cli/cold_texts.txt"
REGISTRY = "crates/weavon-buildutil/src/cli_spec.tsv"
CONTRACT = "crates/weavon-cli/tests/contract_v04/contract.txt"
BUILTIN_HELP_TOPICS = frozenset({
    "agent", "all", "--all", "exit-codes", "licenses", "licences", "version", "selftest", "help", "-h", "--help",
})
INTERNAL_HELP_TOPICS = frozenset({"native-options", "pdfinfo", "noedit", "noindex"})


def registry_rows(root: Path) -> list[list[str]]:
    path = root / REGISTRY
    if not path.is_file():
        return []
    return [line.split("\t") for line in path.read_text(encoding="utf-8").splitlines()[1:] if line]


def help_topics(root: Path) -> set[str]:
    topics = set(BUILTIN_HELP_TOPICS)
    rows = registry_rows(root)
    if rows:
        topics.add("old")
    for row in rows:
        if len(row) < 5 or not row[4]:
            continue
        if row[0] == "group" or (row[0] == "topic" and row[4] not in INTERNAL_HELP_TOPICS):
            topics.add(row[4])
    return topics


def command_options(root: Path) -> dict[str, set[str]]:
    """Use the frozen CLI contract plus options added since the snapshot."""
    commands: dict[str, set[str]] = {}
    aliases = {"serve": "server", "find": "grep"}
    for line in (root / CONTRACT).read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r"cli\.([a-z-]+)(?:\.(-\S+))? = (.+)", line)
        if not match:
            continue
        name, flag, kind = match.groups()
        if kind.startswith("alias of "):
            aliases[name] = kind.removeprefix("alias of ").strip('"')
        elif flag:
            commands.setdefault(name, set()).add(flag)
        else:
            commands.setdefault(name, set())
    for row in registry_rows(root):
        if len(row) < 10 or not row[4]:
            continue
        kind, words, feature, flags = row[0], row[4], row[6], row[9]
        if kind == "legacy" or (kind == "action" and feature != "reserved" and " " not in words):
            slot = commands.setdefault(words, set())
            if kind == "action":
                slot.update(("--help", "--json", "--error-format", "--compat"))
            if flags != "-":
                flag_set = flags.split()
                slot.update(flag_set)
                if kind == "action" and "--output" in flag_set:
                    slot.add("-o")
    for help_text in (root / HELP).read_text(encoding="utf-8").split("\f"):
        usage = re.search(r"^Usage:\s+weavon ([a-z-]+)\b", help_text, re.M)
        if usage and usage[1] in commands:
            commands[usage[1]].update(re.findall(r"(?m)^ +(-[a-zA-Z]|--[a-z][a-z0-9-]*)\b", help_text))
    for name, flags in commands.items():
        source = root / "crates/weavon-cli/src/subcommands" / (name.replace("-", "_") + ".rs")
        if source.is_file():
            text = source.read_text(encoding="utf-8").partition("#[cfg(test)]")[0]
            flags.update(re.findall(r'^(?:\\x20)? +"?(--[a-z][a-z0-9-]*)\b', text, re.M))
    for alias, name in aliases.items():
        if name in commands:
            commands[alias] = commands[name]
    return commands


def _shell_tokens(example: str) -> list[str]:
    try:
        return shlex.split(example)
    except ValueError:
        return example.split()


def command_errors(example: str, commands: dict[str, set[str]], topics: set[str] | None = None) -> list[str]:
    words = _shell_tokens(example)
    name = words[0] if words else "convert"
    arg_start = 1
    if name == "help":
        valid_topics = BUILTIN_HELP_TOPICS if topics is None else topics
        if len(words) == 1 or words[1] in valid_topics:
            return []
        name = words[1]
        arg_start = 2
    if name == "verify":
        if words[1:2] != ["evidence"]:
            return ["expected 'weavon verify evidence BUNDLE'"]
        allowed = {"--format", "--verify-key", "--expected-binary-sha256", "--json", "--error-format"}
        arg_start = 2
    elif name in {"version", "selftest", "licenses", "licences", "lua"}:
        return []
    else:
        if not re.fullmatch("[a-z][a-z0-9-]*", name):
            name = "convert"
            arg_start = 0
        if words[:2] == ["setup", "git"]:
            name = "git-setup"
            arg_start = 2
        if name not in commands:
            if words[0] == "help":
                return [f"unknown help topic 'weavon help {name}'"]
            return [f"unknown command 'weavon {name}'"]
        allowed = commands[name]
    flags: list[str] = []
    for token in words[arg_start:]:
        if token == "--":
            break
        match = FLAG_TOKEN.match(token)
        if match:
            flags.append(match.group(1))
    return [f"unknown option '{flag}' for 'weavon {name}'" for flag in flags if flag not in allowed]


def _mask_markdown_history(text: str, rel: str) -> str:
    def blank(match: re.Match[str]) -> str:
        return "\n" * match[0].count("\n")

    masked = re.sub(r"<!-- facts:history-start -->.*?<!-- facts:history-end -->", blank, text, flags=re.S)
    history = False
    out: list[str] = []
    for line in masked.splitlines(keepends=True):
        if line.startswith("## "):
            history = (rel == "docs/ISSUES.md" and line.startswith("## Closed rows")) or (
                rel == "docs/BENCHMARKS.md" and line.startswith("## First ")
            )
        if history or "<!-- history -->" in line:
            out.append("\n" if line.endswith("\n") else "")
        else:
            out.append(line)
    return "".join(out)


def _jsonld_strings(value: object) -> list[str]:
    if isinstance(value, str):
        return [value]
    if isinstance(value, list):
        out: list[str] = []
        for item in value:
            out.extend(_jsonld_strings(item))
        return out
    if isinstance(value, dict):
        out = []
        for key, item in value.items():
            if key in JSONLD_SKIP_KEYS:
                continue
            if key == "softwareVersion" and isinstance(item, str):
                out.append(f"Weavon {item}")
                continue
            out.extend(_jsonld_strings(item))
        return out
    return []


def _format_jsonld(body: str, newlines: str) -> str:
    try:
        parsed = json.loads(body)
    except json.JSONDecodeError:
        extracted = " ".join(body.split())
    else:
        extracted = " ".join(" ".join(_jsonld_strings(parsed)).split())
    return f"<!-- json-ld --> {extracted}{newlines}" if extracted else newlines


class _HtmlScriptStyleParser(HTMLParser):
    def __init__(self, text: str) -> None:
        super().__init__(convert_charrefs=False)
        self._text = text
        self._line_starts = [0]
        pos = text.find("\n")
        while pos != -1:
            self._line_starts.append(pos + 1)
            pos = text.find("\n", pos + 1)
        self._active_tag: str | None = None
        self._active_start = 0
        self._active_jsonld = False
        self._active_body: list[str] = []
        self.replacements: list[tuple[int, int, str]] = []

    def _offset(self) -> int:
        line, col = self.getpos()
        return self._line_starts[line - 1] + col

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if self._active_tag is None and tag in {"script", "style"}:
            self._active_tag = tag
            self._active_start = self._offset()
            self._active_jsonld = tag == "script" and any(
                key == "type" and value is not None and value.strip().lower() == "application/ld+json"
                for key, value in attrs
            )
            self._active_body = []

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if self._active_tag is None and tag in {"script", "style"}:
            start = self._offset()
            raw = self.get_starttag_text() or ""
            self.replacements.append((start, start + len(raw), "\n" * raw.count("\n")))

    def handle_data(self, data: str) -> None:
        if self._active_tag is not None:
            self._active_body.append(data)

    def handle_endtag(self, tag: str) -> None:
        if self._active_tag != tag:
            return
        end_tag_start = self._offset()
        gt = self._text.find(">", end_tag_start)
        end = gt + 1 if gt != -1 else len(self._text)
        newlines = "\n" * self._text[self._active_start:end].count("\n")
        if self._active_jsonld:
            replacement = _format_jsonld("".join(self._active_body), newlines)
        else:
            replacement = newlines
        self.replacements.append((self._active_start, end, replacement))
        self._active_tag = None
        self._active_body = []


def _mask_html_scripts_and_styles(text: str) -> str:
    parser = _HtmlScriptStyleParser(text)
    parser.feed(text)
    parser.close()
    if not parser.replacements:
        return text
    out: list[str] = []
    cursor = 0
    for start, end, replacement in parser.replacements:
        out.append(text[cursor:start])
        out.append(replacement)
        cursor = end
    out.append(text[cursor:])
    return "".join(out)


def copy_lines(text: str, rel: str) -> Iterator[tuple[int, str]]:
    """Keep the original line number for each command and paragraph."""

    def blank(match: re.Match[str]) -> str:
        return "\n" * match[0].count("\n")

    if rel.endswith(".html"):
        text = _mask_html_scripts_and_styles(text)
    if rel == "site/feed.xml":
        text = text.partition("</entry>")[0]
    text = re.sub(r"<!-- facts:history-start -->.*?<!-- facts:history-end -->", blank, text, flags=re.S)
    history = False
    lines = enumerate(text.splitlines(), 1)
    for number, line in lines:
        if line.startswith("## "):
            history = (rel == "docs/ISSUES.md" and line.startswith("## Closed rows")) or (
                rel == "docs/BENCHMARKS.md" and line.startswith("## First ")
            )
        if history or "<!-- history -->" in line:
            continue
        while line.endswith("\\"):
            line = line[:-1] + " " + next(lines, (0, ""))[1]
        yield number, line


def check_public_copy(root: Path, tracked: list[str]) -> list[str]:
    workspace = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]
    version = workspace["package"]["version"]
    version_tuple = tuple(int(part) for part in version.split("."))
    count = str(len(workspace["members"]))
    oracle = json.loads((root / "spec/inventory/oracle.json").read_text(encoding="utf-8"))["version"].split()[1]
    commands = command_options(root)
    if "convert" not in commands:
        return [f"{CONTRACT}:1: missing CLI command list"]
    topics = help_topics(root)
    known_flags = set.union(*commands.values()) | {"--features"}
    facts = ((RELEASE, version, "Weavon"), (ORACLE, oracle, "Pandoc"), (CRATES, count, "workspace crates"))
    findings = []
    for rel in tracked:
        if not (public_page(rel) or rel in {"site/feed.xml", HELP, REGISTRY}) or not (root / rel).is_file():
            continue
        text = (root / rel).read_text(encoding="utf-8")
        is_md = rel.endswith(".md")
        fence_line_set: set[int] = set()
        if is_md:
            masked_md = _mask_markdown_history(text, rel)
            code_ranges, fence_line_set = scan_markdown_code(masked_md)
            if "fact" in masked_md:
                reported_md_fact_lines: set[tuple[int, str]] = set()
                for code_range in code_ranges:
                    segment = masked_md[code_range.start : code_range.end]
                    for match in FACT_COMMENT_RE.finditer(segment):
                        ln = masked_md.count("\n", 0, code_range.start + match.start()) + 1
                        key = (ln, code_range.kind)
                        if key in reported_md_fact_lines:
                            continue
                        reported_md_fact_lines.add(key)
                        where = "Markdown fenced code block" if code_range.kind == "fence" else "Markdown code span"
                        findings.append(
                            f"{rel}:{ln}: move fact comment out of {where} so it does not render literally"
                        )
        prev_lossless: tuple[int, str] | None = None
        for number, line in copy_lines(text, rel):
            prefix = f"{rel}:{number}: "
            in_fence = is_md and number in fence_line_set
            if in_fence:
                prev_lossless = None
            is_jsonld = line.startswith("<!-- json-ld --> ")
            visible = html.unescape(re.sub(r"<[^>]+>", " ", line))
            visible = " ".join(visible.split())
            prose = re.sub(r"\b\d+ by \d+ landscape\b|`landscape`, `portrait`", "", visible)
            for term in BANNED.findall(prose):
                findings.append(prefix + f"replace '{term}' with plain language")
            for match in OVERCLAIM.finditer(prose):
                term = match.group(0)
                if rel == "docs/UPGRADE-0.4.md" and term.lower() == "fidelity_score":
                    continue
                before = prose[: match.start()]
                clause = before.rsplit(".", 1)[-1].rsplit(";", 1)[-1]
                if OVERCLAIM_DENIAL.search(clause):
                    continue
                findings.append(prefix + f"replace '{term}' with factual check or event wording")
            for term in LOSSLESS_OFFICE.findall(prose):
                findings.append(prefix + f"replace '{term}' because Office conversion is not lossless")
            if prev_lossless is not None and visible:
                next_match = LOSSLESS_NEXT_WORD.match(visible)
                if next_match:
                    findings.append(
                        f"{rel}:{prev_lossless[0]}: replace '{prev_lossless[1]} {next_match.group(1)}' because Office conversion is not lossless"
                    )
            if not visible or in_fence:
                prev_lossless = None
            else:
                tail = re.search(r"\b(lossless)$", visible, re.I)
                prev_lossless = (number, tail.group(1)) if tail else None
            measured = rel.startswith("site/") and 'id="bench-v02-v03-changes"' in line
            if not measured:
                for pattern, expected, label in facts:
                    for match in pattern.finditer(visible):
                        actual = next(value for value in match.groups() if value)
                        if actual != expected:
                            findings.append(prefix + f"stale {label} {actual}, expected {expected}")
                if rel.startswith("site/") and not HISTORICAL_RELEASE.search(line):
                    for match in SITE_RELEASE.finditer(visible):
                        actual = match.group(1)
                        if actual != version:
                            findings.append(prefix + f"stale Weavon {actual}, expected {version}")
                plain_visible = INLINE_MARKUP_RE.sub("", visible)
                for match in FUTURE_TARGET.finditer(plain_visible):
                    target = tuple(int(part) for part in match.group(1).split("."))
                    if target <= version_tuple:
                        findings.append(prefix + f"stale future target '{match.group(0)}' at version {version}")
            if is_jsonld or rel in {HELP, REGISTRY, "docs/adr/0001-commands.md"} or "proposed `weavon help" in line:
                continue
            for example in EXAMPLE.findall(html.unescape(line)):
                findings.extend(prefix + error for error in command_errors(example, commands, topics))
            if rel.startswith("site/"):
                for flag in SITE_OPTION.findall(line):
                    if flag not in known_flags:
                        findings.append(prefix + f"unknown option '{flag}'")
    return findings
