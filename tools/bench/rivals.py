#!/usr/bin/env python3
"""Tracks the releases and nightly builds of Pandoc and Quarto 2, and how Weavon compares with them.

    rivals.py check [--strict]      check the stored record and print alerts, without the network
    rivals.py update                read the newest releases and nightly builds from GitHub
    rivals.py record RESULT...      store the results of `breadth.py run` for one Weavon program
    rivals.py quarto --q2 BIN --weavon BIN --pandoc BIN
                                    render with Quarto 2 on Weavon and on Pandoc, and store the comparison

The record is `tools/bench/rivals.json`. `--file` before the command selects a different one.

An alert is one of these.

- A release of Pandoc or Quarto is newer than the last measured one.
- A Pandoc version is faster than Weavon in a row, or Weavon is less than two times as fast.
- In a row below five times, a Pandoc version needs 10% less than the version before it.
- A Quarto format gives no output with Weavon but gives an output with Pandoc.

An alert gives exit code 0, or 1 with --strict. Exit code 2 is an error, for
example a record that is not valid. `update` sends the token in GITHUB_TOKEN when
it is set. It gives exit code 3 when it cannot read GitHub, and it then leaves the
record as it is.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import pathlib
import re
import statistics
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from collections.abc import Callable, Iterator

BENCH_DIR = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(BENCH_DIR))
import breadth  # noqa: E402
import pdf_engines  # noqa: E402
import run as bench_run  # noqa: E402
from breadth_inputs import INPUT_DATE  # noqa: E402

RECORD = BENCH_DIR / "rivals.json"
KIND = "weavon-rivals"
SCHEMA_VERSION = 1
GITHUB = "https://api.github.com/repos/"
RELEASES = {"pandoc": "jgm/pandoc", "quarto": "quarto-dev/q2"}
PANDOC_NIGHTLY = "jgm/pandoc/actions/workflows/nightly.yml/runs?status=success&per_page=5"
KEPT = 5
FASTER_PANDOC = 0.10
QUARTO_STATES = ("equal", "different", "failed", "not supported")

VERSION = re.compile(r"\d+(?:\.\d+)+(?:-[\w.]+)?")
DATE = re.compile(r"\d{4}-\d{2}-\d{2}(T\d{2}:\d{2}:\d{2}Z)?$")
COMMIT = re.compile(r"[0-9a-f]{40}$")
DIGEST = re.compile(r"sha256:[0-9a-f]{64}$")

QUARTO_TEXT = """\
---
title: Pump station
---

# Start procedure {#sec-start}

Open the *inlet* valve, then push the **start** button. See @sec-start and the [manual](https://example.com).

::: {.callout-warning}
Do not run a pump with the outlet valve closed.
:::

1. Read the level.
2. Start pump 1.

| Item | Part |
|------|-----:|
| Pump | P-100 |
| Valve | V-220 |

The flow is $Q = A v$.[^flow]

```python
def flow(area, speed):
    return area * speed
```

[^flow]: The area is in square metres.
"""
QUARTO_FORMATS = (
    "native", "json", "markdown", "gfm", "commonmark", "latex", "typst", "rst", "org", "plain", "docx", "odt", "pptx", "epub",
)

# Quarto writes the path of a temporary folder into some documents.
QUARTO_FOLDER = re.compile(rb"[^\"'<>\s]*quarto-pipeline_\w+/")
# Quarto accepts only the usual file name suffix for Typst.
QUARTO_SUFFIX = {"typst": "typ"}


class RivalsError(RuntimeError):
    pass


def empty_record() -> dict:
    return {
        "kind": KIND, "schema_version": SCHEMA_VERSION, "checked_utc": "",
        "pandoc": {"releases": [], "nightlies": []}, "quarto": {"releases": []},
        "speed": None, "quarto_compatibility": None,
    }


def problems(record: object) -> Iterator[str]:
    if not isinstance(record, dict) or record.get("kind") != KIND or record.get("schema_version") != SCHEMA_VERSION:
        yield f"the file is not a {KIND} record of schema {SCHEMA_VERSION}"
        return
    if record.keys() != empty_record().keys():
        yield f"the keys are {sorted(record)}, not {sorted(empty_record())}"
        return
    if record["checked_utc"] and not DATE.match(record["checked_utc"]):
        yield f"checked_utc {record['checked_utc']!r} is not a date"
    for name in RELEASES:
        for release in record[name]["releases"]:
            if not release.get("version") or not DATE.match(release.get("published", "")):
                yield f"{name} release {release} has no version or no date"
            for asset, digest in release.get("assets", {}).items():
                if not DIGEST.match(digest):
                    yield f"{name} {release['version']}: {asset} has no SHA-256 digest"
    for nightly in record["pandoc"]["nightlies"]:
        if not COMMIT.match(nightly.get("commit", "")) or not DATE.match(nightly.get("date", "")):
            yield f"pandoc nightly {nightly} has no commit or no date"
    if speed := record["speed"]:
        if not DATE.match(speed.get("measured_utc", "")) or not speed.get("weavon", {}).get("sha256") or not speed.get("rivals"):
            yield "speed has no date, no Weavon program or no rivals"
        for name, row in speed.get("rows", {}).items():
            if row.keys() - {breadth.WEAVON, *speed["rivals"]} or not all(isinstance(v, (int, float)) and v > 0 for v in row.values()):
                yield f"speed row {name} has an unknown tool or a value that is not a time"
    if quarto := record["quarto_compatibility"]:
        if not DATE.match(quarto.get("measured_utc", "")) or not quarto.get("quarto") or not quarto.get("weavon"):
            yield "quarto_compatibility has no date, no Quarto version or no Weavon version"
        for name, state in quarto.get("formats", {}).items():
            if state not in QUARTO_STATES:
                yield f"quarto format {name} has the state {state!r}"


def load(path: pathlib.Path) -> dict:
    try:
        record = json.loads(path.read_text(encoding="utf-8")) if path.exists() else empty_record()
    except json.JSONDecodeError as error:
        raise RivalsError(f"{path.name}: {error}") from None
    if found := list(problems(record)):
        raise RivalsError(f"{path.name}: {'; '.join(found)}")
    return record


def store(path: pathlib.Path, record: dict) -> None:
    if found := list(problems(record)):
        raise RivalsError("; ".join(found))
    part = path.with_name(path.name + ".part")
    part.write_text(json.dumps(record, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    part.replace(path)


def version_key(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in re.findall(r"\d+", version))


def alerts(record: dict) -> Iterator[str]:
    speed = record["speed"]
    measured = [name.removeprefix("pandoc-") for name in speed["rivals"]] if speed else []
    newest = max((r["version"] for r in record["pandoc"]["releases"]), key=version_key, default="")
    if newest and newest not in measured:
        yield f"Pandoc {newest} has no speed result. Run breadth.py run --pandoc with it"
    quarto = record["quarto_compatibility"]
    newest = max((r["version"] for r in record["quarto"]["releases"]), key=version_key, default="")
    if newest and (not quarto or version_key(quarto["quarto"])[:3] < version_key(newest)[:3]):
        yield f"Quarto {newest} has no compatibility result. Run rivals.py quarto with it"
    if speed:
        yield from speed_alerts(speed)
    if quarto:
        yield from (f"Quarto {quarto['quarto']} fails to write {name} with Weavon" for name, state in quarto["formats"].items() if state == "failed")


def speed_alerts(speed: dict) -> Iterator[str]:
    versions = sorted(speed["rivals"], key=version_key)
    for name, row in sorted(speed["rows"].items()):
        weavon = row.get(breadth.WEAVON)
        for index, rival in enumerate(versions):
            if weavon is None or rival not in row:
                continue
            ratio = row[rival] / weavon
            if ratio < breadth.FASTER_THAN_WEAVON:
                yield f"{name}: {rival} is faster than Weavon, ratio {ratio:.2f}"
            elif ratio < breadth.NO_SPEED_CLAIM:
                yield f"{name}: Weavon is only {ratio:.2f} times as fast as {rival}"
            before = row.get(versions[index - 1]) if index else None
            if before and ratio < breadth.FIND_THE_LIMITER and row[rival] < (1 - FASTER_PANDOC) * before:
                yield f"{name}: {rival} needs {100 - 100 * row[rival] / before:.0f}% less than {versions[index - 1]}, ratio {ratio:.2f}"


def fetch(url: str) -> object:
    headers = {"Accept": "application/vnd.github+json", "User-Agent": "release-tracker"}
    if token := os.environ.get("GITHUB_TOKEN"):
        headers["Authorization"] = f"Bearer {token}"
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=20) as response:
        return json.load(response)


def newest_releases(entries: list[dict]) -> list[dict]:
    found = [
        {
            "version": next(iter(VERSION.findall(f"{entry['tag_name']} {entry['name']}")), entry["tag_name"]),
            "published": entry["published_at"],
            "assets": {a["name"]: a["digest"] for a in entry["assets"] if a.get("digest") and re.search(r"(darwin|macos).*\.(zip|tar\.gz)$", a["name"], re.I)},
        }
        for entry in entries if not entry["draft"]
    ]
    return sorted(found, key=lambda release: release["published"], reverse=True)[:KEPT]


def updated(record: dict, get: Callable[[str], object], now: str) -> dict:
    new = dict(record, checked_utc=now)
    for name, repository in RELEASES.items():
        new[name] = dict(record[name], releases=newest_releases(get(f"{GITHUB}{repository}/releases?per_page=10")))
    runs = get(GITHUB + PANDOC_NIGHTLY)["workflow_runs"]
    new["pandoc"]["nightlies"] = [{"date": run["created_at"], "commit": run["head_sha"], "run": run["id"]} for run in runs][:KEPT]
    return new


def speed_record(results: list[dict]) -> dict:
    programs = {result["tools"][breadth.WEAVON]["sha256"] for result in results}
    if len(programs) != 1:
        raise RivalsError("the results are from different Weavon programs")
    counted = all(t.get("instructions") for r in results for j in r["jobs"] for t in j["tools"].values() if "error" not in t)
    rows = {}
    for result in results:
        for job in result["jobs"]:
            tools = {key: tool for key, tool in job["tools"].items() if key in result["tools"] and "error" not in tool}
            if len(tools) > 1:
                rows[f"{job['id']} x{job['scale']}"] = {
                    key: round(statistics.median(tool["instructions"]) / 1e6, 2) if counted else statistics.median(tool["cpu_ms"])
                    for key, tool in tools.items()
                }
    weavon = results[0]["tools"][breadth.WEAVON]
    return {
        "measured_utc": max(result["measured_utc"] for result in results),
        "machine": results[0]["machine"]["cpu_model"],
        "unit": "million instructions" if counted else "ms of CPU time",
        "weavon": {"version": weavon["version"], "sha256": weavon["sha256"]},
        "rivals": sorted({key for result in results for key in result["tools"] if key != breadth.WEAVON}, key=version_key),
        "rows": rows,
    }


def quarto_state(outputs: dict[str, pathlib.Path], name: str) -> str:
    if not outputs["pandoc"].exists():
        return "not supported"
    if not outputs["weavon"].exists():
        return "failed"
    first, second = (QUARTO_FOLDER.sub(b"", breadth.content(outputs[key], name)) for key in ("weavon", "pandoc"))
    return "equal" if first == second else "different"


def render_with_quarto(q2: pathlib.Path, programs: dict[str, pathlib.Path], folder: pathlib.Path) -> dict[str, str]:
    """Quarto 2 runs the program in QUARTO_PANDOC for each of these formats. The name `pandoc` selects the compat mode of Weavon."""
    (folder / "home").mkdir()
    for key, program in programs.items():
        (folder / key).mkdir()
        (folder / key / "pandoc").symlink_to(program)
        (folder / key / "station.qmd").write_text(QUARTO_TEXT, encoding="utf-8")
    states = {}
    for name in QUARTO_FORMATS:
        outputs = {key: folder / key / f"out.{QUARTO_SUFFIX.get(name, name)}" for key in programs}
        for key, out in outputs.items():
            env = {
                "PATH": os.environ.get("PATH", ""), "HOME": str(folder / "home"), "TMPDIR": str(folder),
                "QUARTO_PANDOC": str(folder / key / "pandoc"), "SOURCE_DATE_EPOCH": INPUT_DATE,
            }
            command = [str(q2), "render", "station.qmd", "--to", name, "-o", out.name]
            done = subprocess.run(command, cwd=folder / key, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120, check=False)
            if done.returncode != 0:
                out.unlink(missing_ok=True)
                last = (done.stderr.strip() or done.stdout.strip()).splitlines()[-1:] or ["no message"]
                print(f"[rivals] {name} with {key}: {bench_run.public_text(last[0])[:200]}", file=sys.stderr)
        states[name] = quarto_state(outputs, name)
    return states


def utc_now() -> str:
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def cmd_check(args: argparse.Namespace) -> int:
    record = load(args.file)
    found = list(alerts(record))
    print(f"{args.file.name} is valid. Last update {record['checked_utc'] or 'never'}. {len(found)} alerts.")
    for text in found:
        print(f"- {text}")
    return 1 if found and args.strict else 0


def cmd_update(args: argparse.Namespace) -> int:
    record = load(args.file)
    try:
        new = updated(record, fetch, utc_now())
    except (urllib.error.URLError, TimeoutError, ConnectionError, json.JSONDecodeError) as error:
        print(f"rivals: cannot read GitHub, the record did not change: {error}", file=sys.stderr)
        return 3
    store(args.file, new)
    return cmd_check(args)


def cmd_record(args: argparse.Namespace) -> int:
    record = load(args.file)
    store(args.file, dict(record, speed=speed_record([breadth.load(path) for path in args.results])))
    return cmd_check(args)


def cmd_quarto(args: argparse.Namespace) -> int:
    record = load(args.file)
    programs = {"weavon": args.weavon.resolve(), "pandoc": args.pandoc.resolve()}
    if not pdf_engines.is_weavon_binary(programs["weavon"]):
        raise RivalsError(f"{args.weavon} is not Weavon")
    with tempfile.TemporaryDirectory(prefix="weavon-rivals-") as tmp:
        formats = render_with_quarto(args.q2.resolve(), programs, pathlib.Path(tmp).resolve())
    compatibility = {
        "measured_utc": utc_now(),
        "quarto": pdf_engines.version_line(args.q2).split()[-1],
        "weavon": pdf_engines.version_line(args.weavon),
        "pandoc": pdf_engines.version_line(args.pandoc),
        "formats": formats,
    }
    store(args.file, dict(record, quarto_compatibility=compatibility))
    print(json.dumps(formats, indent=1))
    return cmd_check(args)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--file", type=pathlib.Path, default=RECORD, help="the record")
    parser.set_defaults(strict=False)
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("check", help="check the record without the network")
    check.set_defaults(call=cmd_check)
    check.add_argument("--strict", action="store_true", help="give exit code 1 when there is an alert")
    commands.add_parser("update", help="read the newest releases from GitHub").set_defaults(call=cmd_update)
    record = commands.add_parser("record", help="store results of breadth.py")
    record.set_defaults(call=cmd_record)
    record.add_argument("results", type=pathlib.Path, nargs="+")
    quarto = commands.add_parser("quarto", help="compare Weavon and Pandoc as the converter of Quarto 2")
    quarto.set_defaults(call=cmd_quarto)
    for name in ("--q2", "--weavon", "--pandoc"):
        quarto.add_argument(name, type=pathlib.Path, required=True)
    args = parser.parse_args(argv)
    try:
        return args.call(args)
    except (RivalsError, breadth.BreadthError, OSError, subprocess.SubprocessError) as error:
        print(f"rivals: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
