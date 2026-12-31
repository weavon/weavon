"""Check public wording, release references and Weavon command examples without a build."""

from __future__ import annotations

import html
import json
import re
import tomllib
from collections.abc import Iterator
from pathlib import Path

from hygiene_docs import public_page

BANNED = re.compile(
    r"\b(?:print-grade|hardened|ergonomics?|fidelity|world-class|battle-tested|leverage|"
    r"utilize|seamlessly|delve|showcase|underscore|pivotal|crucial|vibrant|landscape|"
    r"paradigm|substrate|flywheel)\b", re.I,
)
OVERCLAIM = re.compile(r"\b(?:100/100|fidelity_score|zero leaks|0 leaks|leak-free|no leaks)\b", re.I)
LOSSLESS_OFFICE = re.compile(r"\blossless\s+(?:DOCX|PPTX|Office|round-trip|conversion)\b", re.I)
FUTURE_TARGET = re.compile(r"\bby v?(\d+\.\d+\.\d+)\b", re.I)
QUOTED = re.compile(r'"[^"]*"|\'[^\']*\'')
SCRIPT_RE = re.compile(r"<script\b([^>]*)>(.*?)</script>", re.S | re.I)
STYLE_RE = re.compile(r"<style\b.*?</style>", re.S | re.I)
JSONLD_TYPE_RE = re.compile(r"""\btype\s*=\s*["']application/ld\+json["']""", re.I)
JSONLD_SKIP_KEYS = frozenset({"@context", "@type"})
RELEASE = re.compile(
    r"\b(?:Weavon (?:version )?v?|weavon(?:==|@)|weavon/weavon@v|ghcr\.io/weavon/weavon:v?|"
    r"weavon/weavon/releases/(?:tag|download)/v|rev:\s*v|gh release download v|"
    r"packaging/update_manifests\.py v)(\d+\.\d+\.\d+)\b", re.I,
)
ORACLE = re.compile(r"\bPandoc ([1-9]\.\d+(?:\.\d+)?)\b(?! (?:ms|s|and later|or (?:earlier|older)))", re.I)
CRATES = re.compile(r"\b(\d+) workspace crates\b|\b(?:workspace|Weavon) (?:has|contains) (\d+) crates\b", re.I)
FLAG = re.compile(r"(?<!\S)(--[a-z][a-z0-9-]*|-[a-zA-Z])(?=[\s=]|$)")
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
            if flags != "-":
                slot.update(flags.split())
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


def command_errors(example: str, commands: dict[str, set[str]], topics: set[str] | None = None) -> list[str]:
    words = example.split()
    name = words[0] if words else "convert"
    if name == "help":
        valid_topics = BUILTIN_HELP_TOPICS if topics is None else topics
        if len(words) == 1 or words[1] in valid_topics:
            return []
        name = words[1]
    if name == "verify":
        if words[1:2] != ["evidence"]:
            return ["expected 'weavon verify evidence BUNDLE'"]
        allowed = {"--format", "--verify-key", "--json", "--error-format"}
    elif name in {"version", "selftest", "licenses", "licences", "lua"}:
        return []
    else:
        if not re.fullmatch("[a-z][a-z0-9-]*", name):
            name = "convert"
        if words[:2] == ["setup", "git"]:
            name = "git-setup"
        if name not in commands:
            if words[0] == "help":
                return [f"unknown help topic 'weavon help {name}'"]
            return [f"unknown command 'weavon {name}'"]
        allowed = commands[name]
    flags = FLAG.findall(QUOTED.sub("", example.partition(" -- ")[0]))
    return [f"unknown option '{flag}' for 'weavon {name}'" for flag in flags if flag not in allowed]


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
            out.extend(_jsonld_strings(item))
        return out
    return []


def _replace_script(match: re.Match[str]) -> str:
    newlines = "\n" * match[0].count("\n")
    attrs, body = match.group(1), match.group(2)
    if not JSONLD_TYPE_RE.search(attrs):
        return newlines
    try:
        parsed = json.loads(body)
    except json.JSONDecodeError:
        extracted = " ".join(body.split())
    else:
        extracted = " ".join(" ".join(_jsonld_strings(parsed)).split())
    return f"<!-- json-ld --> {extracted}{newlines}" if extracted else newlines


def copy_lines(text: str, rel: str) -> Iterator[tuple[int, str]]:
    """Keep the original line number for each command and paragraph."""

    def blank(match: re.Match[str]) -> str:
        return "\n" * match[0].count("\n")

    if rel.endswith(".html"):
        text = STYLE_RE.sub(blank, text)
        text = SCRIPT_RE.sub(_replace_script, text)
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
        for number, line in copy_lines(text, rel):
            prefix = f"{rel}:{number}: "
            is_jsonld = line.startswith("<!-- json-ld --> ")
            visible = html.unescape(re.sub(r"<[^>]+>", " ", line))
            visible = " ".join(visible.split())
            prose = re.sub(r"\b\d+ by \d+ landscape\b|`landscape`, `portrait`", "", visible)
            for term in BANNED.findall(prose):
                findings.append(prefix + f"replace '{term}' with plain language")
            if rel != "docs/UPGRADE-0.4.md":
                for term in OVERCLAIM.findall(prose):
                    findings.append(prefix + f"replace '{term}' with factual check or event wording")
            for term in LOSSLESS_OFFICE.findall(prose):
                findings.append(prefix + f"replace '{term}' because Office conversion is not lossless")
            measured = rel.startswith("site/") and 'id="bench-v02-v03-changes"' in line
            if not measured:
                for pattern, expected, label in facts:
                    for match in pattern.finditer(visible):
                        actual = next(value for value in match.groups() if value)
                        if actual != expected:
                            findings.append(prefix + f"stale {label} {actual}, expected {expected}")
                for match in FUTURE_TARGET.finditer(visible):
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
