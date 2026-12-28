#!/usr/bin/env python3
"""Compare the crate tables of docs/adr/0006-crates.md and the plane tables of 0005 with cargo metadata and the Clippy settings of the crates."""

from __future__ import annotations

import argparse
import itertools
import json
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.append(str(ROOT / "tools"))
import tool_missing  # noqa: E402

RECORD = ROOT / "docs/adr/0006-crates.md"
PLANES = ROOT / "docs/adr/0005-four-planes.md"
LAYER_HEADER = "| Crate | Layer | Format links |"
PLANNED_HEADER = "| Crate | Plane | Inputs | Outputs | Allowed dependencies |"
ALLOWLIST_HEADER = "| From | To | Reason |"
DISALLOWED_HEADER = "| Crate | Disallowed method | Reason |"
ARROW_HEADER = "| Arrow | From | To | Owner |"
MODEL_HEADER = "| Plane | Model crate |"
BARRED_HEADER = "| From | Must not reach | Dependents | Dependents with dev links | Reason |"
RANK = {"0": 0, "1": 1, "2a": 2, "2b": 2, "3": 3, "4": 4, "5": 5}
FORMAT_LAYERS = {"2a", "2b"}
PLANE_RULE_LAYERS = {"0", "1", "2a", "2b"}
SPLIT_SUFFIXES = ("-core", "-cold")
NAME = re.compile(r"`([^`]+)`")
ALLOWED = re.compile(r"`([^`]+)`( \(build only\))?")
ALL_KINDS = frozenset({"normal", "build", "dev"})
BUILD_ONLY = frozenset({"build"})
DEV_ONLY = frozenset({"dev"})
PLANE = re.compile(r"\bP\d\b")
PLANE_GROUP = {"P2": "P1"}
RUNTIME_PLANE = "P0"
DENY_LINES = {"#![cfg_attr(not(test), deny(clippy::disallowed_methods))]", "#![deny(clippy::disallowed_methods)]"}


class InputError(Exception):
    pass


@dataclass(frozen=True)
class Row:
    layer: str
    format_links: frozenset[str]


@dataclass(frozen=True)
class Arrow:
    name: str
    sources: frozenset[str]
    targets: frozenset[str]
    owner: str


@dataclass(frozen=True)
class Barred:
    source: str
    target: str
    dependents: int
    dependents_with_dev: int


@dataclass(frozen=True)
class Record:
    layers: dict[str, Row]
    planned: dict[str, dict[str, frozenset[str]]]
    allowlist: frozenset[tuple[str, str]]
    disallowed: frozenset[tuple[str, str]]
    barred: tuple[Barred, ...]


@dataclass(frozen=True)
class Planes:
    models: dict[str, str]
    arrows: tuple[Arrow, ...]


@dataclass(frozen=True)
class Workspace:
    links: dict[str, dict[str, frozenset[str]]]
    folders: dict[str, Path]
    root: Path


def table(text: str, header: str, width: int) -> list[list[str]]:
    lines = [line.strip() for line in text.splitlines()]
    if header not in lines:
        raise InputError(f"no table with the header {header!r}")
    rows = []
    for line in lines[lines.index(header) + 2 :]:
        if not line.startswith("|"):
            break
        cells = [cell.strip() for cell in line.strip("|").split("|")]
        if len(cells) != width:
            raise InputError(f"row {line!r} has {len(cells)} cells, not {width}")
        rows.append(cells)
    return rows


def unique(header: str, pairs) -> dict:
    found = {}
    for key, value in pairs:
        if key in found:
            raise InputError(f"the table {header!r} has more than one row for {key}")
        found[key] = value
    return found


def one_name(cell: str) -> str:
    found = NAME.findall(cell)
    if len(found) != 1:
        raise InputError(f"cell {cell!r} must name one crate")
    return found[0]


def planes_in(cell: str) -> frozenset[str]:
    found = frozenset(PLANE.findall(cell))
    if not found:
        raise InputError(f"cell {cell!r} names no plane")
    return found


def single_plane(cell: str) -> str:
    found = planes_in(cell)
    if len(found) != 1:
        raise InputError(f"cell {cell!r} must name one plane")
    (name,) = found
    return name


def allowed_kinds(cell: str) -> dict[str, frozenset[str]]:
    return {name: BUILD_ONLY if build_only else ALL_KINDS for name, build_only in ALLOWED.findall(cell)}


def parse_record(text: str) -> Record:
    rows = []
    for crate, layer, links in table(text, LAYER_HEADER, 3):
        name = one_name(crate)
        if layer not in RANK:
            raise InputError(f"{name}: unknown layer {layer!r}")
        rows.append((name, Row(layer, frozenset(NAME.findall(links)))))
    layers = unique(LAYER_HEADER, rows)
    planned = unique(PLANNED_HEADER, ((one_name(row[0]), allowed_kinds(row[4])) for row in table(text, PLANNED_HEADER, 5)))
    allowlist = frozenset(unique(ALLOWLIST_HEADER, (((one_name(row[0]), one_name(row[1])), None) for row in table(text, ALLOWLIST_HEADER, 3))))
    disallowed = frozenset(unique(DISALLOWED_HEADER, (((one_name(row[0]), one_name(row[1])), None) for row in table(text, DISALLOWED_HEADER, 3))))
    barred = unique(
        BARRED_HEADER,
        (((row[0], row[1]), Barred(one_name(row[0]), one_name(row[1]), int(row[2]), int(row[3]))) for row in table(text, BARRED_HEADER, 5)),
    )
    return Record(layers, planned, allowlist, disallowed, tuple(barred.values()))


def parse_planes(text: str) -> Planes:
    models = unique(MODEL_HEADER, ((one_name(crate), single_plane(plane)) for plane, crate in table(text, MODEL_HEADER, 2)))
    arrows = unique(
        ARROW_HEADER,
        ((name, Arrow(name, planes_in(sources), planes_in(targets), one_name(owner))) for name, sources, targets, owner in table(text, ARROW_HEADER, 4)),
    )
    return Planes(models, tuple(arrows.values()))


def parse_workspace(metadata: dict) -> Workspace:
    crates = {package["name"] for package in metadata["packages"]}
    links = {}
    for package in metadata["packages"]:
        kinds = {}
        for dep in package["dependencies"]:
            if dep["name"] in crates:
                kinds.setdefault(dep["name"], set()).add(dep["kind"] or "normal")
        links[package["name"]] = {name: frozenset(found) for name, found in kinds.items()}
    folders = {
        package["name"]: Path(package["manifest_path"]).parent
        for package in metadata["packages"]
    }
    return Workspace(links, folders, Path(metadata.get("workspace_root", ROOT)))


def split_parent(crate: str, crates: set[str]) -> str | None:
    for suffix in SPLIT_SUFFIXES:
        base = crate.removesuffix(suffix)
        if base != crate and base.startswith("weavon-") and base in crates:
            return base
    return None


def check_layers(record: Record, links: dict[str, dict[str, frozenset[str]]]) -> list[str]:
    crates = set(links)
    errors = [f"{crate}: crate folder with no row in the layer table" for crate in sorted(crates - record.layers.keys())]
    errors += [
        f"{crate}: row names no workspace crate and no planned crate"
        for crate in sorted(record.layers.keys() - crates - record.planned.keys())
    ]
    errors += [f"{crate}: planned crate with no row in the layer table" for crate in sorted(record.planned.keys() - record.layers.keys())]
    for crate, row in sorted(record.layers.items()):
        parent = split_parent(crate, set(record.layers))
        if parent is not None and record.layers[parent].layer != row.layer:
            errors.append(f"{crate}: split crate in layer {row.layer}, but its parent {parent} is in layer {record.layers[parent].layer}")
    for crate, allowed in sorted(record.planned.items()):
        for dep, kinds in sorted(links.get(crate, {}).items()):
            if dep not in allowed:
                errors.append(f"{crate} -> {dep}: not an allowed dependency of this planned crate")
            else:
                errors += [f"{crate} -> {dep}: {kind} dependency, but the record allows only a build dependency" for kind in sorted(kinds - allowed[dep])]
        for dep in sorted(allowed):
            target = record.layers.get(dep)
            if target is None:
                errors.append(f"{crate} -> {dep}: allowed dependency with no row in the layer table")
                continue
            parent = split_parent(dep, set(record.layers))
            if parent not in (None, crate):
                errors.append(f"{crate} -> {dep}: allowed dependency is a split crate of {parent}")
            if crate in record.layers and RANK[target.layer] > RANK[record.layers[crate].layer]:
                errors.append(f"{crate} -> {dep}: allowed dependency goes up from layer {record.layers[crate].layer} to layer {target.layer}")

    def family(crate: str) -> str:
        return split_parent(crate, crates) or crate

    used_allowlist = set()
    for crate in sorted(crates & record.layers.keys()):
        row = record.layers[crate]
        if row.format_links and row.layer != "2b":
            errors.append(f"{crate}: only a 2b crate has format links")
        found_links = set()
        for dep in sorted(links[crate]):
            if (crate, dep) in record.allowlist:
                used_allowlist.add((crate, dep))
                continue
            target = record.layers.get(dep)
            if target is None:
                continue
            owner = split_parent(dep, crates)
            if owner is not None and owner != crate:
                errors.append(f"{crate} -> {dep}: only {owner} can depend on its split crate {dep}")
            if RANK[target.layer] > RANK[row.layer]:
                errors.append(f"{crate} -> {dep}: goes up from layer {row.layer} to layer {target.layer}")
            elif row.layer in FORMAT_LAYERS and target.layer in FORMAT_LAYERS and family(dep) != family(crate):
                found_links.add(family(dep))
                if row.layer == "2a":
                    errors.append(f"{crate} -> {dep}: a 2a crate links to the format crate {family(dep)}")
                elif family(dep) not in row.format_links:
                    errors.append(f"{crate} -> {dep}: format link not in the fixed list of {crate}")
                elif target.layer == "2b":
                    errors += [
                        f"{crate} -> {dep}: more than one hop, because {dep} links to the 2b crate {link}"
                        for link in sorted(target.format_links)
                        if link in record.layers and record.layers[link].layer == "2b"
                    ]
        errors += [
            f"{crate}: the fixed list names {link}, but {crate} has no link to it"
            for link in sorted(row.format_links - found_links)
        ]
    errors += [
        f"{source} -> {target}: allowlist entry with no such dependency"
        for source, target in sorted(record.allowlist - used_allowlist)
    ]
    return errors


def chain(links: dict[str, dict[str, frozenset[str]]], start: str, target: str) -> list[str]:
    """Returns the crates on a shortest path from start to target, or an empty list."""
    seen, paths = {start}, [[start]]
    for path in paths:
        for dep in sorted(links[path[-1]].keys() - seen):
            if dep == target:
                return [*path, dep]
            seen.add(dep)
            paths.append([*path, dep])
    return []


def check_barred(record: Record, links: dict[str, dict[str, frozenset[str]]]) -> list[str]:
    built = {crate: {dep: kinds for dep, kinds in deps.items() if kinds != DEV_ONLY} for crate, deps in links.items()}
    errors = []
    for row in record.barred:
        unknown = [crate for crate in (row.source, row.target) if crate not in links]
        if unknown:
            errors += [f"{crate}: barred path names no workspace crate" for crate in unknown]
            continue
        path = chain(links, row.source, row.target)
        if path:
            errors.append(f"{row.source} must not reach {row.target}, but the path {' -> '.join(path)} exists")
        for graph, listed, label in ((built, row.dependents, "Dependents"), (links, row.dependents_with_dev, "Dependents with dev links")):
            found = [crate for crate in sorted(graph) if chain(graph, crate, row.target)]
            if len(found) != listed:
                errors.append(f"{row.target}: the column {label!r} says {listed}, but the count is {len(found)}: {', '.join(found)}")
    return errors


def check_planes(record: Record, planes: Planes, links: dict[str, dict[str, frozenset[str]]]) -> list[str]:
    errors = [
        f"{arrow.owner}: owner of the arrow {arrow.name!r} with no row in the layer table"
        for arrow in planes.arrows
        if arrow.owner not in record.layers
    ]
    owners = {}
    for arrow in planes.arrows:
        for pair in itertools.product(sorted(arrow.sources), sorted(arrow.targets)):
            owners.setdefault(pair, set()).add(arrow.owner)
    errors += [
        f"{source} -> {target}: more than one owner, {', '.join(sorted(found))}"
        for (source, target), found in sorted(owners.items())
        if len(found) > 1
    ]

    def group(plane: str) -> str:
        return PLANE_GROUP.get(plane, plane)

    deps = {**{crate: allowed for crate, allowed in record.planned.items() if crate not in links}, **links}
    stops = {arrow.owner for arrow in planes.arrows} | {crate for crate, plane in planes.models.items() if plane == RUNTIME_PLANE}

    def reach(start: str) -> set[str]:
        found, todo = {start}, [start]
        while todo:
            for dep in deps.get(todo.pop(), ()):
                if dep not in found and dep not in stops:
                    found.add(dep)
                    todo.append(dep)
        return found

    for crate in sorted(deps):
        if crate not in record.layers or record.layers[crate].layer not in PLANE_RULE_LAYERS:
            continue
        reached = {
            group(planes.models[model])
            for model in reach(crate) & planes.models.keys()
            if planes.models[model] != RUNTIME_PLANE and (crate, model) not in record.allowlist
        }
        owned = {
            frozenset((group(source), group(target)))
            for arrow in planes.arrows
            if arrow.owner == crate
            for source in arrow.sources
            for target in arrow.targets
        }
        errors += [
            f"{crate}: reaches the model crates of {first} and {second}, but owns no arrow between them"
            for first, second in itertools.combinations(sorted(reached), 2)
            if frozenset((first, second)) not in owned
        ]
    return errors


def read_toml(path: Path) -> dict:
    return tomllib.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}


def check_disallowed(record: Record, workspace: Workspace) -> list[str]:
    errors = []
    root_keys = read_toml(workspace.root / "clippy.toml").keys()
    for crate in sorted({crate for crate, _ in record.disallowed} & workspace.folders.keys()):
        folder = workspace.folders[crate]
        config = read_toml(folder / "clippy.toml")
        listed = {entry if isinstance(entry, str) else entry.get("path") for entry in config.get("disallowed-methods", [])}
        errors += [
            f"{crate}: clippy.toml has no disallowed-methods entry for {method}"
            for owner, method in sorted(record.disallowed)
            if owner == crate and method not in listed
        ]
        errors += [f"{crate}: clippy.toml does not repeat the key {key} of the root clippy.toml" for key in sorted(root_keys - config.keys())]
        lib = folder / "src/lib.rs"
        lines = {line.strip() for line in lib.read_text(encoding="utf-8").splitlines()} if lib.is_file() else set()
        if not DENY_LINES & lines:
            errors.append(f"{crate}: src/lib.rs does not deny clippy::disallowed_methods")
    return errors


def cargo_metadata() -> dict:
    result = tool_missing.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(result.stdout)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--record", type=Path, default=RECORD, help="the crate record to read")
    parser.add_argument("--planes", type=Path, default=PLANES, help="the plane record to read")
    parser.add_argument("--metadata", type=Path, help="read cargo metadata JSON from this file and do not run cargo")
    args = parser.parse_args(argv)
    try:
        record = parse_record(args.record.read_text(encoding="utf-8"))
        planes = parse_planes(args.planes.read_text(encoding="utf-8"))
        metadata = json.loads(args.metadata.read_text(encoding="utf-8")) if args.metadata else cargo_metadata()
        workspace = parse_workspace(metadata)
        clippy_errors = check_disallowed(record, workspace)
    except tool_missing.ToolMissing as error:
        print(f"check_crates: {error}", file=sys.stderr)
        return tool_missing.EXIT_TOOL_MISSING
    except (OSError, ValueError, KeyError, InputError, subprocess.CalledProcessError) as error:
        print(f"check_crates: {error}", file=sys.stderr)
        return 2
    errors = check_layers(record, workspace.links) + check_planes(record, planes, workspace.links) + check_barred(record, workspace.links) + clippy_errors
    for error in errors:
        print(f"check_crates: {error}", file=sys.stderr)
    if errors:
        return 1
    for crate in sorted(record.planned.keys() - workspace.links.keys()):
        print(f"planned: {crate}")
    count = sum(len(deps) for deps in workspace.links.values())
    print(f"check_crates: {len(workspace.links)} crates and {count} links agree with {args.record.name} and {args.planes.name}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
