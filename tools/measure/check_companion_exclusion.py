"""Check the root workspace and account for the companion changes without building.

    check_companion_exclusion.py --ledger ledger.json [--tree default.tree next.tree]
        [--map default.map next.map] [--symbols default.nm next.nm]

The ledger has a "bytes" total for the pool of credited bytes and an ordered
"ranges" list. Partition [0, bytes) without gaps. Each range has integer
"start" and "end", one "owner" (W16 or W23), a unique text "offset" ID and
both "default" and "next". Each feature holds "base" and "candidate" reports
from size_ledger.py --json for that change. Each report needs "stripped_bytes"
and "sections". Give absent sections zero bytes on the side without them.

If a section grows, name it in the feature's "explanations" object and give
the reason. Neither the file nor the section sum may grow in a W23 range.
Supply paired text dumps for each target to check linked code and assets.
"""

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FEATURES = ("default", "next")
FORBIDDEN = re.compile(
    r"(?:^|[/\\\s(])companions[/\\]"
    r"|weavon[-_](?:brotli|press|proof|einvoice[-_]eval)"
    r"|brotli.{0,48}dict"
    r"|glyph[-_ ]?optics|glyph[-_ ]?(?:reference|ref)[-_ ]?(?:table|bank)"
    r"|(?:browser[-_ ]?)?editor[-_. /\\]*(?:bg[-_.])?wasm"
    r"|weavon(?:[-_]wasm)?(?:[-_]bg)?\.wasm"
    r"|web[/\\]\S*\.wasm",
    re.IGNORECASE,
)


def unique_keys(pairs: list) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate key {key!r}")
        result[key] = value
    return result


def byte_count(value, where: str) -> int:
    if type(value) is not int or value < 0:
        raise ValueError(f"{where} needs a nonnegative integer")
    return value


def report(data: dict, where: str) -> tuple[int, dict[str, int]]:
    size = byte_count(data.get("stripped_bytes"), where)
    sections = data.get("sections")
    if not isinstance(sections, dict) or not sections or not all(name.strip() for name in sections):
        raise ValueError(f"{where} needs named sections")
    total = sum(byte_count(n, f"{where} {name}") for name, n in sections.items())
    if not 0 < total <= size:
        raise ValueError(f"{where} has {total} section bytes in a {size} byte file")
    return size, sections


def delta(pair: dict, where: str) -> tuple[int, int]:
    if not isinstance(pair, dict) or not all(isinstance(pair.get(side), dict) for side in ("base", "candidate")):
        raise ValueError(f"{where} needs base and candidate reports")
    before, old = report(pair["base"], f"{where} base")
    after, new = report(pair["candidate"], f"{where} candidate")
    if old.keys() != new.keys():
        raise ValueError(f"{where} missing sections {sorted(old.keys() ^ new.keys())}")
    growth = {name for name in new if new[name] > old[name]}
    reasons = pair.get("explanations", {})
    if not isinstance(reasons, dict) or growth != reasons.keys() or any(
        not isinstance(reason, str) or not reason.strip() for reason in reasons.values()
    ):
        raise ValueError(f"{where} needs explanations for exactly these growing sections {sorted(growth)}")
    return after - before, sum(new.values()) - sum(old.values())


def check_ledger(data: dict) -> dict[str, tuple[int, int]]:
    if not isinstance(data, dict) or not isinstance(data.get("ranges"), list):
        raise ValueError("expected a ledger with ranges")
    extent = byte_count(data.get("bytes"), "ledger bytes")
    cursor = 0
    offsets = set()
    totals = {}
    for row in data["ranges"]:
        if not isinstance(row, dict) or row.get("owner") not in ("W16", "W23"):
            raise ValueError(f"expected one owner at byte {cursor}")
        start = byte_count(row.get("start"), "start")
        end = byte_count(row.get("end"), "end")
        if start != cursor or not start < end <= extent:
            raise ValueError(f"expected a range starting at {cursor} within {extent} bytes, got [{start}, {end})")
        cursor = end
        offset = row.get("offset")
        if not isinstance(offset, str) or not offset.strip() or offset.strip() in offsets:
            raise ValueError(f"missing or reused offset {offset!r} at byte {start}")
        offsets.add(offset.strip())
        for feature in FEATURES:
            where = f"{row['owner']} {offset} {feature}"
            file_bytes, section_bytes = delta(row.get(feature), where)
            if row["owner"] == "W23":
                if file_bytes > 0 or section_bytes > 0:
                    raise ValueError(f"{where} grew by {file_bytes:+} file bytes and {section_bytes:+} section bytes")
                files, sections = totals.get(feature, (0, 0))
                totals[feature] = files + file_bytes, sections + section_bytes
    if cursor != extent or not totals:
        raise ValueError(f"expected W23 evidence and all {extent} bytes accounted for, got {cursor}")
    return totals


def check_workspace(root: Path) -> None:
    manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    workspace = manifest["workspace"]
    companions = (root / "companions").resolve()
    if companions.is_dir() and companions not in {(root / p).resolve() for p in workspace.get("exclude", [])}:
        raise ValueError("Cargo.toml must exclude the companions directory")

    def check_edge(where: str, name: str, path: str | None) -> None:
        if FORBIDDEN.search(name) or (path and (root / path.replace("\\", "/")).resolve().is_relative_to(companions)):
            raise ValueError(f"{where} includes {name} {path or ''}".rstrip())

    for field in ("members", "default-members"):
        for member in workspace.get(field, []):
            check_edge(f"Cargo.toml {field}", member, member)
    for deps in (workspace.get("dependencies", {}), manifest.get("replace", {}), *manifest.get("patch", {}).values()):
        for name, dep in deps.items():
            spec = dep if isinstance(dep, dict) else {}
            check_edge("Cargo.toml", spec.get("package", name), spec.get("path"))

    for feature in FEATURES:
        command = ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked", "--offline"]
        if feature == "next":
            command.extend(["--features", "weavon-cli/next"])
        proc = subprocess.run(command, cwd=root, capture_output=True, text=True)
        if proc.returncode:
            raise ValueError(f"{feature} cargo metadata failed. {proc.stderr.strip()}")
        packages = json.loads(proc.stdout)["packages"]
        if not isinstance(packages, list) or not packages:
            raise ValueError(f"no workspace packages for {feature}")
        for package in packages:
            check_edge(feature, package["name"], package["manifest_path"])
            for dep in package["dependencies"]:
                check_edge(f"{feature} {package['name']}", dep["name"], dep.get("path"))


def check_dump(path: Path, feature: str) -> None:
    with path.open(encoding="utf-8-sig") as lines:
        content = False
        for number, line in enumerate(lines, 1):
            if "\x00" in line:
                raise ValueError(f"{feature} {path} needs a text dump")
            if line.strip():
                content = True
            match = FORBIDDEN.search(line)
            if match:
                raise ValueError(f"{feature} {path}:{number} contains {match.group().strip()}")
        if not content:
            raise ValueError(f"{feature} {path} is empty")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--ledger", type=Path, required=True)
    for option in ("--tree", "--map", "--symbols"):
        parser.add_argument(option, type=Path, nargs=2, metavar=("DEFAULT", "NEXT"), action="append", dest="dumps")
    args = parser.parse_args(argv)
    try:
        check_workspace(args.root.resolve())
        totals = check_ledger(json.loads(args.ledger.read_text(encoding="utf-8"), object_pairs_hook=unique_keys))
        for pair in args.dumps or []:
            for feature, path in zip(FEATURES, pair):
                check_dump(path, feature)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"FAIL {error}", file=sys.stderr)
        return 1
    for feature, (files, sections) in totals.items():
        print(f"PASS {feature} workspace and W23 ledger, file {files:+} B, sections {sections:+} B")
    print(f"Checked {len(args.dumps or [])} pairs of text dumps")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
