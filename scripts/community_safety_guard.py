"""Removes a comment that asks readers to download and run a remote script.

The workflow `.github/workflows/community-safety-guard.yml` runs this script
for each new or edited comment on an issue, a pull request, or a discussion,
and on a schedule for the review comments of pull requests from forks. When
the author is new to the project (UNTRUSTED_ASSOCIATIONS) and the comment is a
lure, the script deletes the comment, or hides it as abuse when the delete
fails, and posts a notice in the same thread. The script prints one JSON line
for each comment and never prints the comment text.

A lure is a command that downloads code and runs it, or that decodes hidden
code and runs it. A download from an official address (OFFICIAL) with no
hidden part, for example the README install commands, is not a lure.

Run `python3 scripts/community_safety_guard.py --scan < text.md` to print the
rules that a text matches.
"""

from __future__ import annotations

import argparse
import html
import json
import os
import re
import subprocess
import sys
import unicodedata
from collections.abc import Callable
from dataclasses import dataclass
from enum import Enum
from pathlib import Path

UNTRUSTED_ASSOCIATIONS = {"NONE", "FIRST_TIMER", "FIRST_TIME_CONTRIBUTOR"}

# GitHub serves the commits of each fork and each pull request ref under the
# path of the parent repository, so an official path names main, a release tag
# or a release file, never a commit.
_PATH = r"/[\w./-]*"
OFFICIAL = re.compile(
    r"(?:https?://)?(?:"
    rf"(?:www\.)?weavon\.org(?:{_PATH})?"
    r"|sh\.rustup\.rs/?"
    rf"|github\.com/weavon/weavon/releases/(?:latest/)?download{_PATH}"
    rf"|raw\.githubusercontent\.com/weavon/weavon/(?:(?:refs/heads/)?main|(?:refs/tags/)?v\d+\.\d+\.\d+){_PATH}"
    rf"|raw\.githubusercontent\.com/homebrew/install/head{_PATH}"
    r")"
)

_SINK = r"(?:\b(?:iex|invoke-expression)\b|scriptblock\]::create\b)"
_ENCODED_OPTION = "|".join("encodedcommand"[:n] for n in range(len("encodedcommand"), 0, -1)) + "|ec"
_FOLDER = r"(?:/[\w./-]*/)?"
_WRAPPERS = rf"(?:{_FOLDER}(?:sudo|doas|env|nohup|exec|command|busybox|xargs)\s+|-u\s+\w+\s+|-[^\s|]+\s+|\w+=[^\s|]*\s+)*"
_SHELL = r"(?:(?:ba|z|da|k|fi)?sh|powershell|pwsh)(?:\.exe)?\b(?!\s*:)"
_INTERPRETER = r"(?:python[0-9.]*|perl|ruby|node)(?:\.exe)?(?=\s*(?:-\s|-$|$|[;&|)]))"

# A scan reads these events from left to right. Each repeat is bounded or stops
# at a character that starts the next event, so a comment of the largest size
# that GitHub accepts cannot slow the scan down and outlive the job.
EVENTS = re.compile(
    "|".join(
        f"(?P<{name}>{pattern})"
        for name, pattern in {
            "newline": r"\n(?![ \t]*\|)",
            "separator": r";|&&",
            "pipe_to_shell": rf"\|&?\s*{_WRAPPERS}(?={_FOLDER}(?:{_SHELL}|{_INTERPRETER}))",
            "pipe_to_iex": rf"\|\s*(?:(?:%|foreach(?:-object)?)\s*\{{\s*)?(?:&\s*)?(?={_SINK})",
            "shell_argument": (
                r"\b(?:(?:ba|z|da|k|fi)?sh|eval|source)\s+(?:-[^\s|]+\s+){0,4}[\"']?(?:\$\(|<\()"
                r"|<<<\s*[\"']?\$\(|(?<![^\s;&|])\.\s+<\("
            ),
            "iex_saved": rf"{_SINK}\s*\(?\s*(?:[\"']?\$(?!\()|(?:gc|get-content|cat|type)\s)",
            "iex_argument": rf"{_SINK}(?=\s*[($&{{\[@]|\s+[\"'-]\S|[\"'][\w$(])",
            "call_string": r"[&.][ \t]*\([ \t]*(?=[\"'])",
            "download": (
                r"\b(?:curl|wget|fetch|irm|iwr|invoke-restmethod|invoke-webrequest|start-bitstransfer)\b(?:\.exe\b)?"
                r"|\.download(?:string|file|data)(?:async)?\b"
            ),
            "decode": r"\bbase64\b[^\n|;]{0,80}?\s(?:-[a-z]*d[a-z]*|--decode)\b|\bfrombase64string\b",
            "hidden": (
                r"\[char\]\s*\(?\d|-join\b|[\"']\s*\+\s*[\"'$(]"
                r"|[\"'][^\"'\n]{0,200}\{\d+\}[^\"'\n]{0,200}[\"']\s*\)?\s*-f\b"
            ),
            "lolbin": r"\b(?:mshta|certutil|bitsadmin|rundll32|regsvr32)\b",
            "powershell": r"\b(?:powershell|pwsh)\b",
            "encoded": rf"\s[-/](?:{_ENCODED_OPTION})\s+[\"']?(?!/)[a-z0-9+/=]{{16}}",
            "parenthesis": r"[()]",
        }.items()
    ),
    re.MULTILINE,
)

LOLBINS = {
    "mshta": re.compile(r"\A(?:\.exe)?\s+[\"']?(?:https?://|javascript:|vbscript:|\\\\)"),
    "certutil": re.compile(r"[-/]urlcache\b"),
    "bitsadmin": re.compile(r"/transfer\b"),
    "rundll32": re.compile(r"javascript:"),
    "regsvr32": re.compile(r"[-/]i:\s*[\"']?(?:https?://|\\\\)"),
}

_URL = re.compile(r"\b[a-z][a-z0-9+.-]{1,10}://[^\s'\"()<>,]+")
_BARE_HOST = re.compile(
    r"(?<![\w./@:-])(?:(?:[a-z0-9-]+\.)+[a-z]{2,24}|\d+(?:\.\d+){3}|\d{8,10}|0x[0-9a-f]{8})(?![\w.-])[^\s'\"()<>,]*"
)


class Source(Enum):
    OFFICIAL = "official"
    OTHER = "other"


def source_of(argument: str) -> Source | None:
    """Where a download command reads from, or None when the text names no address, as in "curl failed"."""
    argument = argument.partition("|")[0]
    places = _URL.findall(argument) + _BARE_HOST.findall(_URL.sub(" ", argument))
    if re.search(r"\$(?!env:)", argument) or not places:
        return Source.OTHER if re.search(r"[$(]", argument) else None
    places = [place.rstrip(".,:!?") for place in places]
    return Source.OFFICIAL if all(OFFICIAL.fullmatch(place) and ".." not in place for place in places) else Source.OTHER


@dataclass
class Statement:
    """What the scan knows about the current shell or PowerShell statement."""

    source: Source | None = None
    decoded: bool = False
    hidden: bool = False
    runs: str | None = None
    depth: int = 0


# A saved download and the `iex $variable` that runs it are at most this many lines apart.
SAVED_LINES = 5


def scan(text: str) -> list[str]:
    """The names of the rules that a normalized text matches, in order and without repeats."""
    found: dict[str, None] = {}
    events = list(EVENTS.finditer(text))
    now = Statement()
    line = 0
    line_source: Source | None = None
    in_powershell = False
    saved_line: int | None = None

    def check(runner: str) -> None:
        shell = runner == "shell"
        if now.source is Source.OTHER and runner != "call":
            found["shell-remote-exec" if shell else "powershell-remote-exec"] = None
        if now.decoded and shell:
            found["shell-base64-exec"] = None
        if (now.decoded or now.hidden) and runner == "iex" or now.hidden and now.source is Source.OTHER and runner == "call":
            found["powershell-obfuscated-exec"] = None

    for index, event in enumerate(events):
        kind = event.lastgroup
        if kind in {"newline", "separator"}:
            now = Statement()
            if kind == "newline":
                line, line_source, in_powershell = line + 1, None, False
        elif kind in {"pipe_to_shell", "pipe_to_iex"}:
            now.source = now.source or line_source
            check("shell" if kind == "pipe_to_shell" else "iex")
        elif kind == "shell_argument":
            now = Statement(runs="shell", depth=1)
        elif kind in {"iex_argument", "iex_saved"}:
            now = Statement(runs="iex")
            if kind == "iex_saved" and saved_line is not None and line - saved_line <= SAVED_LINES:
                found["powershell-variable-exec"] = None
        elif kind == "call_string":
            now.runs = now.runs or "call"
        elif kind == "download":
            end = next((e.start() for e in events[index + 1 : index + 4] if e.group() != "("), len(text))
            now.source = source_of(text[event.end() : min(end, event.end() + 2000)])
        elif kind == "decode":
            now.decoded = True
        elif kind == "hidden":
            now.hidden = True
            now.source = now.source and Source.OTHER
        elif kind == "lolbin":
            rest = text[event.end() : event.end() + 300].partition("\n")[0]
            if LOLBINS[event.group()].search(rest):
                found[f"lolbin-{event.group()}"] = None
        elif kind == "powershell":
            in_powershell = True
        elif kind == "encoded" and in_powershell:
            found["powershell-encoded-command"] = None
        elif event.group() == "(":
            now.depth += 1
        elif event.group() == ")":
            now.depth -= 1
            if now.depth <= 0 and now.runs != "call" and not re.match(r"\.\w", text[event.end() : event.end() + 2]):
                now.runs = None
        if now.runs:
            check(now.runs)
        if now.source is Source.OTHER:
            line_source = Source.OTHER
        if now.source is Source.OTHER or now.decoded:
            saved_line = line
    return list(found)


_FENCE = re.compile(r" {0,3}(`{3,}|~{3,})(.*)")


def _cells(row: str) -> list[str]:
    return re.split(r"(?<!\\)\|", row.strip().removeprefix("|").removesuffix("|"))


def _is_table_start(header: str, delimiter: str) -> bool:
    cells = _cells(delimiter)
    return (
        "|" in header
        and "|" in delimiter
        and not header.startswith("    ")
        and len(cells) == len(_cells(header))
        and all(re.fullmatch(r":?-+:?", cell.strip()) for cell in cells)
    )


def split_tables(text: str) -> str:
    """Puts each cell of a Markdown table on its own line, so a cell border is not a shell pipe."""
    lines = text.split("\n")
    out: list[str] = []
    fence = ""
    in_table = False
    for line, following in zip(lines, [*lines[1:], ""]):
        mark = _FENCE.match(line)
        if fence:
            if mark and mark[1].startswith(fence) and not mark[2].strip():
                fence = ""
        elif mark and not (mark[1][0] == "`" and "`" in mark[2]):
            fence, in_table = mark[1], False
        else:
            in_table = bool(line.strip()) and (in_table or _is_table_start(line, following))
            if in_table:
                line = "\n".join(_cells(line)).replace("\\|", "|")
        out.append(line)
    return "\n".join(out)


def rendered(text: str) -> str:
    """The text without the Markdown and HTML marks that GitHub does not show."""
    text = re.sub(r"<!--(?:.*?-->|.*)", "", text, flags=re.DOTALL)
    text = re.sub(r"</?[a-z][a-z0-9-]*(?:\s[^<>]*)?/?>", "", text, flags=re.IGNORECASE)
    return re.sub(r"\\([!-/:-@\[-`{-~])", r"\1", html.unescape(text).replace("**", ""))


def commands(text: str) -> str:
    """The text in lower case with each command on one line and without characters that a shell ignores."""
    text = "".join(char for char in unicodedata.normalize("NFKC", text) if unicodedata.category(char) != "Cf").lower()
    text = re.sub(r"(\b(?:eval|sh\s+-c)\s+[\"']?)`([^`\n]{1,500})`", r"\1$(\2)", text)
    text = re.sub(r"(?:\\|\^|[ \t]`)\n", " ", text)
    return text.replace("`", "").replace("^", "")


def lure_rules(text: str) -> list[str]:
    """The names of the rules that a comment matches, as source text or as rendered text."""
    text = split_tables(text.replace("\r\n", "\n"))
    return list(dict.fromkeys(scan(commands(text)) + scan(commands(rendered(text)))))


class Kind(Enum):
    ISSUE = "issue_comment"
    REVIEW = "pull_request_review_comment"
    DISCUSSION = "discussion_comment"


THREADS = {Kind.ISSUE: "issue", Kind.REVIEW: "pull_request", Kind.DISCUSSION: "discussion"}


@dataclass(frozen=True)
class Comment:
    kind: Kind
    repo: str
    comment_id: int
    node_id: str
    author: str
    association: str
    is_bot: bool
    body: str
    url: str
    thread_number: int
    discussion_node_id: str


# GitHub gives no user for a comment when the account of its author is deleted.
_DELETED_USER = {"login": "ghost", "type": "User"}


def parse_comment(kind: Kind, repo: str, comment: dict, thread: dict) -> Comment:
    try:
        user = comment["user"] or _DELETED_USER
        return Comment(
            kind=kind,
            repo=repo,
            comment_id=int(comment["id"]),
            node_id=str(comment["node_id"]),
            author=str(user["login"]),
            association=str(comment["author_association"]),
            is_bot=user["type"] == "Bot",
            body=str(comment["body"] or ""),
            url=str(comment["html_url"]),
            thread_number=int(thread["number"]),
            discussion_node_id=str(thread["node_id"]) if kind is Kind.DISCUSSION else "",
        )
    except (KeyError, TypeError, ValueError) as error:
        raise ValueError(f"the {kind.value} data has no usable comment ({error!r})") from error


def notice(removal: str) -> str:
    """The notice after a removal of 'removed', 'hid' or 'failed'."""
    first = {
        "removed": "An automated check removed a suspicious comment from this thread.",
        "hid": "An automated check hid a suspicious comment in this thread.",
        "failed": "An automated check found a suspicious comment in this thread. Do not follow it.",
    }[removal]
    return (
        f"{first} The comment contained a command that downloads or decodes code and runs it.\n\n"
        "Weavon never asks you to run a remote shell command from a comment. "
        "If you ran the command, disconnect the computer from the network, "
        "scan it for malware, and change your passwords from a different computer."
    )


# Runs `gh` with the arguments and returns its output, or None when it fails.
Gh = Callable[[list[str]], "str | None"]

_DELETE_DISCUSSION_COMMENT = "mutation($id: ID!) { deleteDiscussionComment(input: {id: $id}) { comment { id } } }"
_MINIMIZE = "mutation($id: ID!) { minimizeComment(input: {subjectId: $id, classifier: ABUSE}) { minimizedComment { isMinimized } } }"
_ADD_DISCUSSION_COMMENT = (
    "mutation($discussion: ID!, $body: String!) "
    "{ addDiscussionComment(input: {discussionId: $discussion, body: $body}) { comment { id } } }"
)


def graphql(query: str, **variables: str) -> list[str]:
    args = ["api", "graphql", "-f", f"query={query}"]
    for name, value in variables.items():
        args += ["-f", f"{name}={value}"]
    return args


def delete_command(comment: Comment) -> list[str]:
    if comment.kind is Kind.DISCUSSION:
        return graphql(_DELETE_DISCUSSION_COMMENT, id=comment.node_id)
    folder = "issues" if comment.kind is Kind.ISSUE else "pulls"
    return ["api", "--method", "DELETE", f"repos/{comment.repo}/{folder}/comments/{comment.comment_id}"]


def notice_command(comment: Comment, text: str) -> list[str]:
    if comment.kind is Kind.DISCUSSION:
        return graphql(_ADD_DISCUSSION_COMMENT, discussion=comment.discussion_node_id, body=text)
    return ["api", "--method", "POST", f"repos/{comment.repo}/issues/{comment.thread_number}/comments", "-f", f"body={text}"]


def moderate(comment: Comment, gh: Gh, only_delete: bool = False) -> dict:
    """Deletes or hides a lure and posts the notice. The record says what happened.

    With `only_delete`, a failed delete changes nothing, so a repeated sweep
    does not post the same notice again.
    """
    record = {"comment": comment.url, "author": comment.author, "association": comment.association}
    if comment.is_bot or comment.association not in UNTRUSTED_ASSOCIATIONS:
        return {**record, "verdict": "not checked"}
    rules = lure_rules(comment.body)
    if not rules:
        return {**record, "verdict": "clean"}
    record |= {"verdict": "lure", "rules": rules}
    if gh(delete_command(comment)) is not None:
        removal = "removed"
    elif only_delete:
        return {**record, "removal": "failed", "notice": "skipped"}
    elif gh(graphql(_MINIMIZE, id=comment.node_id)) is not None:
        removal = "hid"
    else:
        removal = "failed"
    posted = gh(notice_command(comment, notice(removal))) is not None
    return {**record, "removal": removal, "notice": "posted" if posted else "failed"}


def moderate_event(kind: Kind, path: Path, gh: Gh) -> list[dict]:
    payload = json.loads(path.read_text(encoding="utf-8"))
    try:
        comment, thread, repo = payload["comment"], payload[THREADS[kind]], payload["repository"]["full_name"]
    except (KeyError, TypeError) as error:
        raise ValueError(f"the {kind.value} event has no usable comment ({error!r})") from error
    return [moderate(parse_comment(kind, repo, comment, thread), gh)]


def sweep_reviews(repo: str, gh: Gh) -> list[dict]:
    """Checks the 100 review comments that changed last."""
    listing = gh(["api", f"repos/{repo}/pulls/comments?sort=updated&direction=desc&per_page=100"])
    if listing is None:
        raise ValueError("cannot list the review comments")
    records = []
    for item in json.loads(listing):
        thread = {"number": str(item.get("pull_request_url")).rpartition("/")[2]}
        records.append(moderate(parse_comment(Kind.REVIEW, repo, item, thread), gh, only_delete=True))
    return records


def run_gh(args: list[str]) -> str | None:
    result = subprocess.run(["gh", *args], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        print(f"community-safety-guard: gh failed with exit code {result.returncode}: {result.stderr.strip()}", file=sys.stderr)
        return None
    return result.stdout


def main(argv: list[str] | None = None, gh: Gh = run_gh) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--event", choices=[kind.value for kind in Kind], help="check the comment of the event file GITHUB_EVENT_PATH")
    mode.add_argument("--sweep-reviews", action="store_true", help="check the newest review comments of GITHUB_REPOSITORY")
    mode.add_argument("--scan", action="store_true", help="print the rules that the text on standard input matches")
    args = parser.parse_args(argv)
    if args.scan:
        print(json.dumps(lure_rules(sys.stdin.read())))
        return 0
    try:
        if args.event:
            records = moderate_event(Kind(args.event), Path(os.environ["GITHUB_EVENT_PATH"]), gh)
        else:
            records = sweep_reviews(os.environ["GITHUB_REPOSITORY"], gh)
    except (KeyError, OSError, ValueError) as error:
        print(f"community-safety-guard: {error}", file=sys.stderr)
        return 2
    for record in records:
        print(json.dumps(record, sort_keys=True))
    return 1 if any("failed" in (record.get("removal"), record.get("notice")) for record in records) else 0


if __name__ == "__main__":
    sys.exit(main())
