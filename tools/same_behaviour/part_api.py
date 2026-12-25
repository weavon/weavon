"""Part `api` checks that each published library crate has the same public API on both sides.

The part reads the rustdoc JSON that the pinned toolchain writes with RUSTC_BOOTSTRAP=1. It lists each public
item under its public path, with its signature, fields, variants, trait items
and impls. It does not use item numbers or the file of definition, so a move
of an item into a private child module with a `pub use` gives no difference.
The public items of the inherent impl blocks of one type are one entry, grouped
by the generics and bounds of the block. A move of methods into a new `impl`
block with the same generics and bounds, for example in a child module, gives
no difference. A move into a block with other bounds is a difference.
A type of a different compared crate has its public path, not the path of its
definition.

    python3 -B tools/same_behaviour/part_api.py --baseline VERSION CRATE...

As a program, the file compares crates of this checkout with their release on
crates.io. It refuses each breaking change that `spec/api-breaks.toml` does not
approve.
"""

import argparse
import hashlib
import json
import re
import shutil
import sys
from pathlib import Path

from api_breaks import approval_errors, breaking_changes
from sides import REPO, KitError, Side, load_module

NAME = "api"
FORMAT_VERSIONS = {61}
KEPT_ATTRIBUTES = re.compile(r"non_exhaustive|must_use|repr|deprecated|no_mangle|export_name|automatically_derived")
LIBRARY_KINDS = {"lib", "rlib", "cdylib", "staticlib"}
ID_LISTS = {"fields", "variants", "items", "implementations", "tuple"}
APPROVALS = REPO / "spec" / "api-breaks.toml"


class Reader:
    def __init__(self, doc):
        if doc["format_version"] not in FORMAT_VERSIONS:
            raise KitError(f"rustdoc JSON format {doc['format_version']} is not supported by the kit")
        self.index = doc["index"]
        self.paths = doc["paths"]
        self.crate = self.index[str(doc["root"])]["name"]
        self.aliases = {}
        self.reached = {}
        self.extra = {}
        self._memo = {}
        self._walk(doc["root"], (self.crate,), frozenset())
        self.public = {i: min(paths, key=lambda p: (len(p), p)) for i, paths in self.reached.items()}

    def describe_all(self, aliases=None):
        self.aliases = aliases or {}
        self.entries = {"::".join(p): self.describe(i) for i, paths in self.reached.items() for p in paths}
        self.entries.update(self.extra)
        self._impls()
        return self.entries

    def public_paths(self):
        """Maps the definition path of each public item to its public path."""
        found = {}
        for ident, path in self.public.items():
            entry = self.paths.get(str(ident))
            if entry is not None and entry["crate_id"] == 0:
                found["::".join(entry["path"])] = "::".join(path)
        return found

    def item(self, ident):
        return self.index.get(str(ident))

    def _walk(self, ident, path, visiting):
        item = self.item(ident)
        if item is None or ident in visiting:
            return
        if "module" in item["inner"]:
            for child in item["inner"]["module"]["items"]:
                self._child(child, path, visiting | {ident})
        else:
            self.reached.setdefault(ident, set()).add(path)

    def _child(self, ident, path, visiting):
        item = self.item(ident)
        if item is None or item["visibility"] != "public":
            return
        if "use" in item["inner"]:
            self._reexport(item["inner"]["use"], path, visiting)
        else:
            self._walk(ident, path + (item["name"],), visiting)

    def _reexport(self, use, path, visiting):
        target = self.item(use["id"]) if use["id"] is not None else None
        if not use["is_glob"]:
            if target is None:
                self.extra["::".join(path + (use["name"],))] = f"re-export of {use['source']}"
            else:
                self._walk(use["id"], path + (use["name"],), visiting)
        elif target is None:
            self.extra["::".join(path + ("*",))] = f"glob of {use['source']}"
        elif "module" in target["inner"]:
            for child in target["inner"]["module"]["items"]:
                self._child(child, path, visiting)
        elif "enum" in target["inner"]:
            for variant in target["inner"]["enum"]["variants"]:
                self._walk(variant, path + (self.item(variant)["name"],), visiting)

    def _impls(self):
        blocks = {}
        for ident, item in self.index.items():
            body = item["inner"].get("impl")
            if body is None or body["blanket_impl"] is not None:
                continue
            heads = [body["trait"]["id"]] if body["trait"] else []
            heads.append(self.head_id(body["for"]))
            if all(h is None or h in self.public or str(h) not in self.index for h in heads):
                head = self.resolve_ids({"trait": body["trait"], "for": body["for"]})
                label = hashlib.sha1(json.dumps(head, sort_keys=True).encode()).hexdigest()[:8]
                trait = self.name_of(body["trait"]["id"]) if body["trait"] else "inherent"
                key = f"impl {trait} for {self.name_of(heads[-1]) if heads[-1] is not None else 'type'} [{label}]"
                blocks.setdefault(key, []).append(self.describe(int(ident)))
        for key, described in blocks.items():
            if key.startswith("impl inherent "):
                merged = merge_inherent(described)
                if merged is not None:
                    self.entries[key] = merged
            else:
                self.entries[key] = described[0] if len(described) == 1 else json.dumps(sorted(described))

    @staticmethod
    def head_id(ty):
        for key in ("resolved_path", "borrowed_ref"):
            if key in ty:
                inner = ty[key]
                return inner.get("id") if key == "resolved_path" else Reader.head_id(inner["type"])
        return None

    def describe(self, ident):
        if ident not in self._memo:
            self._memo[ident] = None
            item = self.item(ident)
            body = {
                "kind": next(iter(item["inner"])),
                "inner": self.resolve_ids(item["inner"]),
                "deprecation": self.resolve_ids(item["deprecation"]),
                "attrs": [a for a in map(json.dumps, item["attrs"]) if KEPT_ATTRIBUTES.search(a)],
            }
            self._memo[ident] = json.dumps(body, sort_keys=True)
        return self._memo[ident]

    def name_of(self, ident):
        if ident in self.public:
            return "::".join(self.public[ident])
        entry = self.paths.get(str(ident))
        if entry is None:
            return None
        if entry["crate_id"] == 0:
            return entry["path"][-1]
        path = "::".join(entry["path"])
        return self.aliases.get(path, path)

    def resolve_ids(self, value, key=None):
        if isinstance(value, dict):
            named = isinstance(value.get("id"), int) and self.name_of(value["id"]) is not None
            cleaned = {}
            for name, inner in value.items():
                if name == "id" and isinstance(inner, int):
                    cleaned["item"] = self.name_of(inner) or f"unresolved {value.get('path')}"
                elif name == "impls":
                    continue
                elif not (named and name == "path"):
                    cleaned[name] = self.resolve_ids(inner, name)
            return cleaned
        if isinstance(value, list):
            if key in ID_LISTS and not any(isinstance(v, dict) for v in value):
                children = {json.dumps(None) if c is None else self.child(c) for c in value}
                return sorted(children - {None})
            return [self.resolve_ids(v) for v in value]
        return value

    def child(self, ident):
        item = self.item(ident)
        if item is None or "module" in item["inner"]:
            return None
        if item["visibility"] not in ("public", "default"):
            return None
        return json.dumps({"name": item["name"], "item": json.loads(self.describe(ident))}, sort_keys=True)


def merge_inherent(described):
    by_shape = {}
    for block in map(json.loads, described):
        impl = block["inner"]["impl"]
        if impl["items"]:
            shape = dict(block, inner={"impl": {k: v for k, v in impl.items() if k != "items"}})
            by_shape.setdefault(json.dumps(shape, sort_keys=True), set()).update(impl["items"])
    if not by_shape:
        return None
    return json.dumps({s: sorted(i) for s, i in by_shape.items()}, sort_keys=True)


def read_all(paths):
    """Reads the rustdoc JSON of each crate. A type of one of these crates gets its public path in the others."""
    readers = {name: Reader(json.loads(Path(path).read_text(encoding="utf-8"))) for name, path in paths.items()}
    aliases = {}
    for reader in readers.values():
        aliases.update(reader.public_paths())
    return {name: reader.describe_all(aliases) for name, reader in readers.items()}


def compare(crate, base, head):
    differences = []
    for path in sorted(set(base) | set(head)):
        if path not in head:
            differences.append(f"api: {crate}: removed {path[:160]}")
        elif path not in base:
            differences.append(f"api: {crate}: added {path[:160]}")
        elif base[path] != head[path]:
            differences.append(f"api: {crate}: changed {path[:160]}")
    return differences


def libraries(side, crates):
    done = side.cargo(["metadata", "--no-deps", "--format-version", "1", "--offline"], merge=False)
    packages = json.loads(done.stdout)["packages"]
    names = {}
    for package in packages:
        library = next((t for t in package["targets"] if LIBRARY_KINDS & set(t["kind"])), None)
        if library and package.get("publish") != []:
            names[package["name"]] = library["name"].replace("-", "_")
    unknown = sorted(set(crates or ()) - names.keys())
    if unknown:
        raise KitError(f"{', '.join(unknown)}: not a published library crate on {side.role}")
    return {name: lib for name, lib in names.items() if not crates or name in crates}


def document(side, names):
    if not names:
        return {}
    shutil.rmtree(side.target / "doc", ignore_errors=True)
    args = ["doc", "--no-deps", "--lib", *(a for n in sorted(names) for a in ("-p", n))]
    side.cargo(args, {"RUSTC_BOOTSTRAP": "1", "RUSTDOCFLAGS": "-Z unstable-options --output-format json"})
    files = {name: side.target / "doc" / f"{lib}.json" for name, lib in names.items()}
    missing = sorted(name for name, path in files.items() if not path.is_file())
    if missing:
        raise KitError(f"cargo doc wrote no JSON on {side.role} for {', '.join(missing)}")
    return read_all(files)


def run(sides, crates):
    base_names = libraries(sides.base, crates)
    head_names = base_names if sides.head is sides.base else libraries(sides.head, crates)
    base = document(sides.base, base_names)
    head = base if sides.head is sides.base else document(sides.head, head_names)
    differences = []
    for crate in sorted(set(base) | set(head)):
        if crate not in head:
            differences.append(f"api: crate {crate} is a published library on base only")
        elif crate not in base:
            differences.append(f"api: crate {crate} is a published library on head only")
        else:
            differences += compare(crate, base[crate], head[crate])
    return differences


def release_side(folder, baseline, crates):
    (folder / "src").mkdir(parents=True, exist_ok=True)
    (folder / "src" / "lib.rs").write_text("", encoding="utf-8")
    shutil.copyfile(REPO / "rust-toolchain.toml", folder / "rust-toolchain.toml")
    dependencies = "".join(f'{crate} = "={baseline}"\n' for crate in crates)
    (folder / "Cargo.toml").write_text(
        f'[package]\nname = "api-baseline"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\n{dependencies}',
        encoding="utf-8",
    )
    return Side("base", baseline, folder, folder / "target", folder / "bin")


def main(argv):
    parser = argparse.ArgumentParser(description="Compares the public API with a release on crates.io.")
    parser.add_argument("--baseline", required=True, metavar="VERSION")
    parser.add_argument("crates", nargs="+", metavar="CRATE")
    args = parser.parse_args(argv)
    paths = load_module("paths", REPO / "tools" / "paths.py")
    folder = paths.cargo_target_dir() / "api-breaks"
    head_side = Side("head", "HEAD", REPO, folder / "head", folder / "bin")
    try:
        names = libraries(head_side, args.crates)
        head = document(head_side, names)
        base = document(release_side(folder / "base", args.baseline, args.crates), names)
    except KitError as error:
        print(f"api-breaks: {error}", file=sys.stderr)
        return 2
    found = [change for crate in names for change in breaking_changes(crate, base[crate], head[crate])]
    errors = approval_errors(found, APPROVALS.read_text(encoding="utf-8"), args.baseline)
    for error in errors:
        print(f"api-breaks: {error}")
    items = sum(map(len, head.values()))
    print(f"api-breaks: {items} items in {len(names)} crates, {len(found)} breaking changes since {args.baseline}, {len(errors)} errors")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
