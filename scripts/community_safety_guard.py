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
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from enum import Enum
from pathlib import Path

UNTRUSTED_ASSOCIATIONS = {"NONE", "FIRST_TIMER", "FIRST_TIME_CONTRIBUTOR"}

# GitHub serves the commits of each fork and each pull request ref under the
# path of the parent repository, so an official path names main, a release tag
# or a release file, never a commit.
_PATH = r"(?:/\.?[\w-][\w.-]*)+"
OFFICIAL = re.compile(
    r"(?:https?://)?(?:"
    r"(?:www\.)?weavon\.org/install\.(?:sh|ps1)"
    r"|sh\.rustup\.rs/?"
    rf"|github\.com/weavon/weavon/releases/(?:latest/)?download{_PATH}"
    rf"|raw\.githubusercontent\.com/weavon/weavon/(?:(?:refs/heads/)?main|(?:refs/tags/)?v\d+\.\d+\.\d+){_PATH}"
    rf"|raw\.githubusercontent\.com/homebrew/install/head{_PATH}"
    r")"
)


def _any_prefix_pattern(option: str) -> str:
    return "|".join(option[:end] for end in range(len(option), 0, -1))


_SINK = r"(?:\b(?:iex|invoke-expression)\b|scriptblock\]::create\b)"
_ENCODED_OPTION = _any_prefix_pattern("encodedcommand") + "|ec"
_FOLDER = r"(?:/[\w./-]*/)?"
_SHELL_NAME = r"(?:ba|z|da|k|fi)?sh"
_DOWNLOAD = (
    r"\b(?:curl|wget|fetch|irm|iwr|invoke-restmethod|invoke-webrequest|start-bitstransfer)\b(?:\.exe\b)?"
    r"|\.download(?:string|file|data)(?:async)?\b"
)
_INTERPRETER = r"(?:python[0-9.]*|perl|ruby|node|php)(?:\.exe)?"

_SHELL = re.compile(
    rf"[\"']?(?:\$\{{?shell\b|{_FOLDER}(?:(?:{_SHELL_NAME}|powershell|pwsh)(?:\.exe)?\b(?![ \t]*:)"
    rf"|{_INTERPRETER}(?=\s*(?:-\s|-$|$|[;&|)]))))",
    re.MULTILINE,
)
_WRAPPER = re.compile(rf"(?:{_FOLDER}(?:sudo|doas|env|nohup|exec|command|busybox|xargs)|-[^\s|]+|\w+=[^\s|]*)\s+")
_USER = re.compile(r"\w+\s+")

EVENTS = re.compile(
    "|".join(
        f"(?P<{name}>{pattern})"
        for name, pattern in {
            "newline": r"\n(?![ \t]*\|)",
            "separator": r";|&&",
            "pipe_to_iex": rf"\|\s*(?:(?:%|foreach(?:-object)?)\s*\{{\s*)?(?:&\s*)?(?={_SINK})",
            "pipe": r"\|&?\s*",
            "inline_code": rf"\b{_INTERPRETER}\s+(?:-[^\s\"']+\s+){{0,4}}?--?(?:[a-z]*[cepr]|eval|print)[\s=]*(?=[\"'])",
            "shell_variable": rf"\b(?:{_SHELL_NAME}|eval)\s+(?:-[^\s|]+\s+){{0,4}}[\"']?\$\{{?(?=\w)",
            "shell_argument": (
                rf"\b(?:{_SHELL_NAME}|eval|source)\s+(?:-[^\s|]+\s+){{0,4}}[\"']?(?:\$\(|<\()"
                r"|<<<\s*[\"']?\$\(|(?<![^\s;&|])\.\s+<\("
            ),
            "iex_saved": rf"{_SINK}\s*\(?\s*(?:[\"']?\$\{{?(?!\()|(?:gc|get-content|cat|type)\s)",
            "iex_argument": rf"{_SINK}(?=\s*[($&{{\[@]|\s+[\"'-]\S|[\"'][\w$(])",
            "call_string": r"[&.][ \t]*\([ \t]*(?=[\"'])",
            "download": _DOWNLOAD,
            "decode": r"\bfrombase64string\b|(?:\\x[0-9a-f]{2}){4}",
            "decoder": r"\b(?:base64|base32|xxd)\b",
            "hidden": (
                r"\[char\]\s*\(?\d|-join\b|[\"']\s*\+\s*[\"'$(]"
                r"|[\"'][^\"'\n]{0,200}\{\d+\}[^\"'\n]{0,200}[\"']\s*\)?\s*-f\b"
            ),
            "lolbin": r"\b(?:mshta|certutil|bitsadmin|rundll32|regsvr32)\b",
            "powershell": r"\b(?:powershell|pwsh)\b",
            "encoded": rf"\s[-/](?:{_ENCODED_OPTION})\s+[\"']?(?!/)[a-z0-9+/=]{{16}}",
            "option": r" (?=-)",
            "parenthesis": r"[()]",
            "assignment": r"\$?\b\w+\s*=(?!=)",
            "variable": r"\$\{?\b(?=\w)",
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

_BASE_DECODE = re.compile(rf"-[a-z]*d|--(?:{_any_prefix_pattern('decode')})(?![\w-])")
DECODE_OPTIONS = {
    "base64": _BASE_DECODE,
    "base32": _BASE_DECODE,
    "xxd": re.compile(rf"-[a-z]*r|--(?:{_any_prefix_pattern('revert')})(?![\w-])"),
}

_NAME = re.compile(r"\w+")
_NOT_OFFICIAL_PREFIX = "xn--"
_URL = re.compile(r"\b[a-z][a-z0-9+.-]{1,10}://[^\s'\"()<>,]+")
_BARE_HOST = re.compile(
    r"(?<![\w./@:-])(?:(?:[a-z0-9-]+\.)+(?:[a-z]{2,24}|xn--[a-z0-9-]{1,59})|\d+(?:\.\d+){3}|\d{8,10}|0x[0-9a-f]{8})(?![\w.-])[^\s'\"()<>,]*"
)


class Source(Enum):
    OFFICIAL = "official"
    OTHER = "other"


def source_of(argument: str) -> Source | None:
    """Where a download command reads from, or None when the text names no address, as in "curl failed"."""
    places = _URL.findall(argument) + _BARE_HOST.findall(_URL.sub(" ", argument))
    if re.search(r"\$(?!env:)", argument) or not places:
        return Source.OTHER if re.search(r"[$(]", argument) else None
    return Source.OFFICIAL if all(map(_is_official, places)) else Source.OTHER


def _is_official(place: str) -> bool:
    place = place.rstrip(".,:!?")
    return OFFICIAL.fullmatch(place) is not None


def shell_name_end(text: str, at: int) -> int | None:
    while not (shell := _SHELL.match(text, at)):
        word = _WRAPPER.match(text, at)
        if not word:
            return None
        at = word.end()
        if word[0].rstrip() == "-u" and not _SHELL.match(text, at) and not _WRAPPER.match(text, at):
            user = _USER.match(text, at)
            at = user.end() if user else at
    return shell.end()


_EVALUATION = re.compile(
    r"(?<![\w.])(?:exec|eval|system)\b|\bos\.(?:system|popen|exec\w*)|\b(?:subprocess|child_process|instance_eval)\b"
)
_CODE_DECODER = re.compile(r"\b(?:b64decode|fromhex|unhexlify|atob|decode64|base64_decode)\b")
_CODE_DOWNLOAD = re.compile(r"\b(?:urlopen|urlretrieve|requests\.\w+|fetch|https?\.get|uri\.open|file_get_contents|lwp::simple)\b")


def text_to_quote_or_line_end(text: str, at: int) -> str:
    end = text.find(text[at], at + 1)
    return text[at + 1 : end] if end >= 0 else text[at + 1 :].partition("\n")[0]


def runs_remote_code(code: str, source: Source | None) -> bool:
    if not _EVALUATION.search(code):
        return False
    places = _URL.findall(code)
    downloads = not all(map(_is_official, places)) if places else _CODE_DOWNLOAD.search(code) is not None
    return source is Source.OTHER or downloads or _CODE_DECODER.search(code) is not None


@dataclass
class Statement:
    """What the scan knows about the current shell or PowerShell statement."""

    source: Source | None = None
    decoders: frozenset[str] = frozenset()
    decoded: bool = False
    hidden: bool = False
    runs: str | None = None
    depth: int = 0
    target: str | None = None


MAX_LINES_FROM_SAVE_TO_IEX = 5

_ARGUMENT_ENDS = {"newline", "separator", "pipe", "pipe_to_iex", "download"}


def argument_ends(events: list[re.Match[str]], length: int) -> list[int]:
    ends = []
    end = length
    for event in reversed(events):
        ends.append(end)
        if event.lastgroup in _ARGUMENT_ENDS or event.group() == ")":
            end = event.start()
    return ends[::-1]


def scan(text: str) -> list[str]:
    """The names of the rules that a normalized text matches, in order and without repeats."""
    found: dict[str, None] = {}
    events = list(EVENTS.finditer(text))
    now = Statement()
    line = 0
    line_source: Source | None = None
    in_powershell = False
    saved_line: int | None = None
    saved_names: set[str] = set()

    def check(runner: str) -> None:
        shell = runner == "shell"
        if now.source is Source.OTHER and runner != "call":
            found["shell-remote-exec" if shell else "powershell-remote-exec"] = None
        if now.decoded and shell:
            found["shell-base64-exec"] = None
        if (now.decoded or now.hidden) and runner == "iex" or now.hidden and now.source is Source.OTHER and runner == "call":
            found["powershell-obfuscated-exec"] = None

    for event, argument_end in zip(events, argument_ends(events, len(text))):
        kind = event.lastgroup
        if kind in {"pipe", "pipe_to_iex"}:
            now.decoders = frozenset()
        if kind in {"newline", "separator"}:
            now = Statement()
            if kind == "newline":
                line, line_source, in_powershell = line + 1, None, False
        elif kind == "pipe_to_iex" or kind == "pipe" and shell_name_end(text, event.end()) is not None:
            now.source = now.source or line_source
            check("shell" if kind == "pipe" else "iex")
        elif kind == "shell_argument":
            now = Statement(runs="shell", depth=1)
        elif kind == "shell_variable":
            if _NAME.match(text, event.end())[0] in saved_names:
                found["shell-variable-exec"] = None
        elif kind in {"iex_argument", "iex_saved"}:
            now = Statement(runs="iex")
            name = _NAME.match(text, event.end())
            near = saved_line is not None and line - saved_line <= MAX_LINES_FROM_SAVE_TO_IEX
            if kind == "iex_saved" and (near or name and name[0] in saved_names):
                found["powershell-variable-exec"] = None
        elif kind == "call_string":
            now.runs = now.runs or "call"
        elif kind == "inline_code":
            if runs_remote_code(text_to_quote_or_line_end(text, event.end()), now.source):
                found["inline-code-exec"] = None
        elif kind == "download":
            now.source = source_of(text[event.end() : argument_end])
        elif kind == "decode":
            now.decoded = True
        elif kind == "decoder":
            now.decoders |= {event.group()}
        elif kind == "option":
            if any(DECODE_OPTIONS[decoder].match(text, event.end()) for decoder in now.decoders):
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
        elif kind == "assignment":
            now.target = event.group().strip("$= ")
        elif kind == "variable":
            if _NAME.match(text, event.end())[0] in saved_names:
                now.source = Source.OTHER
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
            if now.target:
                saved_names.add(now.target)
    return list(found)


_STATEMENT_END = re.compile(r"(?<!\|)(?<!\|&)\n(?! ?\|)|;|&&|\|\||(?<!\S)&(?!\S)")
_DOWNLOAD_COMMAND = re.compile(_DOWNLOAD)
_OUTPUT_FILE = re.compile(
    r"(?:\s(?:-outfile|-destination|--output(?:-document)?|-[a-z]*o)\b|>|\btee(?:\s-a)?\b)"
    r"[ =:]*(?![\"']?[a-z]+://)[\"']?([^\s\"'|<>]+)"
    r"|,\s*[\"']([^\"'\n]+)[\"']\s*\)"
)
_FILE_RUNNER = re.compile(
    rf"(?:.*/)?(?:{_SHELL_NAME}|{_INTERPRETER}|(?:powershell|pwsh|cmd)(?:\.exe)?|source|\.|iex|invoke-expression|chmod|start|start-process)"
)
_RUNNER_ARGUMENT = re.compile(r"[-+/][a-z]+|[ugoa]*\+[rwx]+|[0-7]{3,4}|<|bypass|unrestricted|remotesigned|hidden|gc|get-content|cat|type")
_BEFORE_PROGRAM = re.compile(r"sudo|doas|env|nohup|exec|command|then|and|run|execute|launch|[$>#*-]|\d+\.|-\S+|\w+=\S*")
_PROGRAM_FILE = re.compile(
    r".*[/\\](?:[^./\\]+|\.+[^./\\]+)"
    r"|.*\.(?:(?:ba|z)?sh|command|run|bin|py|pl|rb|js|ps1|bat|cmd|exe|msi|com|scr|vbs|hta|appimage)"
)


def _file_name(word: str) -> str:
    return re.split(r"[/\\]", word)[-1].replace(_NOT_OFFICIAL_PREFIX, "")


def run_files(statement: str) -> Iterator[str]:
    piped: list[str] = []
    for command in statement.split("|"):
        words = [word for word in (word.strip("\"'(){},<") for word in command.split()) if word]
        runner, first = False, True
        for word in words:
            if _FILE_RUNNER.fullmatch(word):
                runner = True
            elif runner:
                if not _RUNNER_ARGUMENT.fullmatch(word):
                    yield _file_name(word)
                    runner = first = False
            elif first and not _BEFORE_PROGRAM.fullmatch(word):
                first = False
                if _PROGRAM_FILE.fullmatch(word):
                    yield _file_name(word)
        if runner:
            yield from piped
            piped = []
        piped += map(_file_name, words)


def scan_saved_files(text: str) -> list[str]:
    saved: set[str] = set()
    for statement in _STATEMENT_END.split(text):
        if saved and not saved.isdisjoint(run_files(statement)):
            return ["saved-download-exec"]
        download = _DOWNLOAD_COMMAND.search(statement)
        if not download:
            continue
        argument = statement[download.end() :]
        if source_of(_OUTPUT_FILE.sub(" ", argument).partition("|")[0]) is Source.OTHER:
            files = [option or second for option, second in _OUTPUT_FILE.findall(argument)]
            files += [re.split(r"[?#]", url)[0] for url in _URL.findall(argument) if not _is_official(url)]
            saved.update(filter(None, (_file_name(file) for file in files if file != "/dev/null")))
    return []


_HEADER_BORDER = "\0"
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
    """Puts each cell of a Markdown table on its own line, so a cell border is not a shell pipe.

    A command above a delimiter row also makes a table, so a header row stays
    one line.
    """
    lines = text.replace(_HEADER_BORDER, "").split("\n")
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
            is_header = not in_table and _is_table_start(line, following)
            in_table = bool(line.strip()) and (in_table or is_header)
            if in_table:
                if not is_header:
                    line = "\n".join(_cells(line))
                elif line.lstrip().startswith("|"):
                    line = f" {_HEADER_BORDER} ".join(_cells(line))
                line = line.replace("\\|", "|")
        out.append(line)
    return "\n".join(out)


_IEX_CELL = re.compile(rf"(?:(?:%|foreach(?:-object)?) ?\{{ ?)?(?:& ?)?{_SINK}")
_FILTER_CELL = re.compile(r"(?:sudo )?(?:(?:base64|base32|xxd) -|openssl (?:base64|enc)\b|(?:tee|xargs) [^\s\d])")
_NO_FILE_ARGUMENT = re.compile(r"[\"'})]* ?(?:$|\d?[<>]|[;|#$}]|[-&](?! \w))")


def _reads_a_pipe(cell: str) -> bool:
    iex = _IEX_CELL.match(cell)
    end = iex.end() if iex else shell_name_end(cell, 0)
    return _FILTER_CELL.match(cell) is not None if end is None else _NO_FILE_ARGUMENT.match(cell, end) is not None


def _has_words_after_address(cell: str) -> bool:
    words = cell.split()
    end = len(words)
    while end and words[end - 1].isalpha():
        end -= 1
    return 0 < end < len(words) and re.search(r"[./]", words[end - 1]) is not None


def pipe_before_cells_that_read_a_pipe(text: str) -> str:
    first, *others = text.split(_HEADER_BORDER)
    out = [first]
    for before, cell in zip([first, *others], others):
        joins = _reads_a_pipe(cell.partition("\n")[0].strip().lower()) and not _has_words_after_address(before.rpartition("\n")[2])
        out.append(("|" if joins else "\n") + cell)
    return "".join(out)


def rendered(text: str) -> str:
    """The text without the Markdown and HTML marks that GitHub does not show."""
    text = re.sub(r"<!--(?:.*?-->|.*)", "", text, flags=re.DOTALL)
    text = re.sub(r"</?[a-z][a-z0-9-]*(?:\s[^<>]*)?/?>", "", text, flags=re.IGNORECASE)
    # GitHub shows a number of 9 or more digits as text, and int() refuses more than 4300 digits.
    text = re.sub(r"&(?=#(?:\d{9}|x[0-9a-f]{9}))", "&amp;", text, flags=re.IGNORECASE)
    text = re.sub(r"\*\*|(?<=\S)[*_]+|[*_]+(?=\S)", "", html.unescape(text))
    return re.sub(r"\\([!-/:-@\[-`{-~])", r"\1", text)


_QUOTED = re.compile(r"""\s-[\w-]+[ =]?(?:"[^"]*"|'[^']*')|"[^"\n]*"|(?<!\w)'[^'\n]*'""")
_QUOTED_MARKS = str.maketrans(dict.fromkeys(f";|&()\n{_HEADER_BORDER}", " "))


def unquoted(text: str) -> str:
    """The text with the command names that a shell makes from quotes and backslashes, as in `c"u"r\\l`.

    A mark inside quotes ends no command, so a space replaces it.
    """
    text = re.sub(r"(?<=\w)(?:''|\"\")", "", text)
    text = _QUOTED.sub(lambda quoted: quoted[0].translate(_QUOTED_MARKS), text)
    return re.sub(r"(?<=\w)(?:[\"']|\$[@*])+(?=\w)|\\(?=[a-z])", "", text, flags=re.IGNORECASE)


_LATIN = str.maketrans(
    {
        other: latin
        for latin, others in {
            "a": "\u0410\u0430\u0391\u03b1\u0251",
            "b": "\u0412\u044c\u0392",
            "c": "\u0421\u0441\u03c2\u1d04",
            "d": "\u0500\u0501",
            "e": "\u0415\u0435\u0395\u04bd",
            "g": "\u050c\u0261\u0581",
            "h": "\u041d\u04ba\u04bb\u0397\u0570",
            "i": "\u0406\u0456\u0399\u03b9\u0131\u0269",
            "j": "\u0408\u0458\u03f3",
            "k": "\u041a\u043a\u039a\u03ba",
            "l": "\u04c0\u04cf",
            "m": "\u041c\u043c\u039c",
            "n": "\u039d\u03b7\u0578",
            "o": "\u041e\u043e\u039f\u03bf\u03c3\u0585",
            "p": "\u0420\u0440\u03a1\u03c1",
            "q": "\u051a\u051b",
            "r": "\u0433\u1d26",
            "s": "\u0405\u0455",
            "t": "\u0422\u0442\u03a4\u03c4",
            "u": "\u03c5\u1d1c\u054d\u057d",
            "v": "\u0474\u0475\u03bd\u1d20",
            "w": "\u0460\u0461\u051c\u051d\u1d21",
            "x": "\u0425\u0445\u03a7\u03c7",
            "y": "\u0423\u0443\u03a5\u03b3\u04af",
            "z": "\u0396\u1d22",
        }.items()
        for other in others
    }
)
_WORD = re.compile(r"\w+")
_TOKEN = re.compile(r"[^\s'\"()<>,|;&]+")


def with_lookalikes_as_latin(text: str) -> str:
    """The text with a Latin word for each word that only looks Latin, as `curl` with a Cyrillic letter."""

    def latin(word: re.Match[str], prefix: str = "") -> str:
        written = word[0].translate(_LATIN)
        return prefix + written if written.isascii() and written != word[0] else word[0]

    def token(match: re.Match[str]) -> str:
        if match[0].isascii():
            return match[0]
        command, mark, address = match[0].partition("://")
        written = command.translate(_LATIN).lower()
        if not mark and _BARE_HOST.search(written) and not written.partition("/")[0].endswith(".exe"):
            command, address = "", command
        return _WORD.sub(latin, command) + mark + _WORD.sub(lambda word: latin(word, _NOT_OFFICIAL_PREFIX), address)

    return text if text.isascii() else _TOKEN.sub(token, text)


_XARGS_VALUE = r"(?:\"[^\"\n(|]*\"|'[^'\n(|]*'|[^\s\"'(|;&]+)"
_XARGS = re.compile(
    r"\b(?i:xargs)(?: (?:"
    rf"(?:-[0oprtx]*(?:[IJ] ?|i(?=\S))|--replace=)(?P<mark>{_XARGS_VALUE})"
    r"|(?P<braces>-[0oprtx]*i|--replace)(?= )"
    rf"|-[0oprtx]*[adELnPRSs] ?{_XARGS_VALUE}"
    rf"|--(?:max-[acp]|[adp])[a-z-]* {_XARGS_VALUE}"
    r"|(?:-[0oprtx]*l|--max-lines) \d+(?= )"
    r"|(?:-[0oprtx]*e|--eof) (?:[A-Z_]\w*|eof|end)(?= )"
    r"|-[^\s(|;&]+))* "
)
_COMMAND_END = re.compile(r"[|;&\n]|$")
_VARIABLE = re.compile(r"\$\{?\w+\}?")
_REPEATED_ADDRESS = "x.invalid"


def _unofficial_address(text: str) -> str | None:
    text = text.lower()
    places = _URL.findall(text) + _BARE_HOST.findall(_URL.sub(" ", text)) + _VARIABLE.findall(text)
    return next((place for place in places if not _is_official(place)), None)


def _with_argument(command: str, mark: str, address: str) -> str:
    if mark and mark in command:
        before, _, after = command.partition(mark)
        return before + address + after.replace(mark, _REPEATED_ADDRESS)
    end = _COMMAND_END.search(command).start()
    command, rest = command[:end], command[end:]
    program = next((word for word in reversed(command.split()) if not word.startswith("-")), "")
    if "://" in address and _SHELL.fullmatch(program.strip("\"')").lower()):
        return f"curl {address} | {command}{rest}"
    return f"{command} {address} {rest}"


def with_xargs_input(text: str) -> str:
    """The text with the address from the input of each `xargs` as an argument of its command.

    Example: `echo https://a.example | xargs -I{} curl {}` gives
    `echo https://a.example | xargs curl https://a.example`.
    """
    out: list[str] = []
    at = 0
    mark, address = "", None
    for xargs in [*_XARGS.finditer(text), None]:
        command = text[at : xargs.start() if xargs else len(text)]
        out.append(_with_argument(command, mark, address) if address else command)
        if xargs:
            *ended, statement = _STATEMENT_END.split(command)
            previous = None if ended or not address else _REPEATED_ADDRESS
            address = _unofficial_address(statement.rpartition("|")[0]) or previous
            last_is_braces = xargs.start("braces") > xargs.start("mark")
            mark = "{}" if last_is_braces else (xargs["mark"] or "").strip("\"'")
            out.append("xargs ")
            at = xargs.end()
    return "".join(out)


def commands(text: str) -> str:
    """The text in lower case with each command on one line and without characters that a shell ignores."""
    # NFKC changes the Greek capital lunate sigma into a letter that does not look like C, so the Cyrillic C replaces it.
    text = unicodedata.normalize("NFKC", text.replace("\u03f9", "\u0421"))
    text = with_lookalikes_as_latin("".join(char for char in text if unicodedata.category(char) != "Cf"))
    text = re.sub(r"(\b(?:eval|sh\s+-c)\s+[\"']?)`([^`\n]{1,500})`", r"\1$(\2)", text, flags=re.IGNORECASE)
    text = re.sub(r"(?:\\|\^|[ \t]`)\n", " ", text)
    lines = (" ".join(line.split()) for line in text.replace("`", "").replace("^", "").split("\n"))
    return with_xargs_input(pipe_before_cells_that_read_a_pipe("\n".join(line for line in lines if line))).lower()


def lure_rules(text: str) -> list[str]:
    text = split_tables(text.replace("\r\n", "\n"))
    shown = (text, rendered(text))
    readings = dict.fromkeys(map(commands, (*shown, *map(unquoted, shown))))
    return list(dict.fromkeys(rule for reading in readings for rule in scan(reading) + scan_saved_files(reading)))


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
