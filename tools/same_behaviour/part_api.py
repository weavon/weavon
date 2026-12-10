"""Part `api` checks that each published library crate has the same public API on both sides.

The part reads the rustdoc JSON that the pinned toolchain writes with RUSTC_BOOTSTRAP=1. It lists each public
item under its public path, with its signature, fields, variants, trait items
and impls. It does not use item numbers or the file of definition, so a move
of an item into a private child module with a `pub use` gives no difference.
"""

import hashlib
import json
import re
import shutil
from pathlib import Path

from sides import KitError

NAME = "api"
FORMAT_VERSIONS = {61}
KEPT_ATTRIBUTES = re.compile(r"non_exhaustive|must_use|repr|deprecated|no_mangle|export_name|automatically_derived")
LIBRARY_KINDS = {"lib", "rlib", "cdylib", "staticlib"}
ID_LISTS = {"fields", "variants", "items", "impls", "implementations", "tuple"}


class Reader:
    def __init__(self, doc):
        if doc["format_version"] not in FORMAT_VERSIONS:
            raise KitError(f"rustdoc JSON format {doc['format_version']} is not supported by the kit")
        self.index = doc["index"]
        self.paths = doc["paths"]
        self.crate = self.index[str(doc["root"])]["name"]
        self.reached = {}
        self.extra = {}
        self._memo = {}
        self._walk(doc["root"], (self.crate,), frozenset())
        self.public = {i: min(paths, key=lambda p: (len(p), p)) for i, paths in self.reached.items()}
        self.entries = {"::".join(p): self.describe(i) for i, paths in self.reached.items() for p in paths}
        self.entries.update(self.extra)
        self._impls()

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
                key = f"impl {trait} for {self.name_of(heads[-1]) if heads[-1] else 'type'} [{label}]"
                blocks.setdefault(key, []).append(self.describe(int(ident)))
        for key, described in blocks.items():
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
        return "::".join(entry["path"]) if entry["crate_id"] != 0 else entry["path"][-1]

    def resolve_ids(self, value, key=None):
        if isinstance(value, dict):
            named = isinstance(value.get("id"), int) and self.name_of(value["id"]) is not None
            cleaned = {}
            for name, inner in value.items():
                if name == "id" and isinstance(inner, int):
                    cleaned["item"] = self.name_of(inner) or f"unresolved {value.get('path')}"
                elif not (named and name == "path"):
                    cleaned[name] = self.resolve_ids(inner, name)
            return cleaned
        if isinstance(value, list):
            if key in ID_LISTS:
                children = [self.child(c) for c in value if c is not None]
                return sorted(c for c in children if c is not None)
            return [self.resolve_ids(v) for v in value]
        return value

    def child(self, ident):
        item = self.item(ident)
        if item is None or "module" in item["inner"]:
            return None
        if item["visibility"] not in ("public", "default"):
            return None
        return json.dumps({"name": item["name"], "item": json.loads(self.describe(ident))}, sort_keys=True)


def read(path):
    return Reader(json.loads(Path(path).read_text(encoding="utf-8"))).entries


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
    return {name: read(path) for name, path in files.items()}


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
