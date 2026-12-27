"""Finds the breaking changes between two versions of the entries that `part_api` reads.

A change is breaking when code that compiles with the old entry can stop to
compile with the new one. The rules follow the SemVer page of the Cargo book.
When no rule permits a change, the change is breaking.
"""

import copy
import hashlib
import json
import re
import subprocess
import tomllib
from dataclasses import dataclass
from datetime import date

MEMBER_LISTS = {"fields", "variants", "items", "tuple"}
NOT_BREAKING = {
    "deprecation",
    "implementations",
    "provided_trait_methods",
    "is_synthetic",
    "has_stripped_fields",
    "has_stripped_variants",
}
BREAKING_ATTRIBUTES = re.compile(r"non_exhaustive|repr|no_mangle|export_name")


class Entry:
    def __init__(self, body):
        self.members = {}
        self.hides_field = False
        if "kind" in body:
            self.kind = body["kind"]
            self.open = any("non_exhaustive" in a for a in body["attrs"])
            self.fixed = self._fixed(body)
        else:
            self.kind = "inherent impl"
            self.fixed = None
            for block, items in body.items():
                self.members.update({(block, m["name"]): m["item"] for m in map(json.loads, items)})

    def _fixed(self, value, key=None):
        if isinstance(value, dict):
            self.hides_field |= value.get("has_stripped_fields", False)
            return {k: self._fixed(v, k) for k, v in value.items() if k not in NOT_BREAKING}
        if not isinstance(value, list):
            return value
        if key == "attrs":
            return [a for a in value if BREAKING_ATTRIBUTES.search(a)]
        if key == "inputs":
            return [self._fixed(v[1] if isinstance(v, list) else v) for v in value]
        if key in MEMBER_LISTS and all(isinstance(v, str) for v in value):
            for member in map(json.loads, value):
                if member is None:
                    self.hides_field = True
                else:
                    self.members[member["name"]] = member["item"]
            return None
        return [self._fixed(v) for v in value]


def parsed(text):
    return json.loads(text) if text[:1] in ("{", "[") else text


def without_permitted_changes(old, new):
    old, new = copy.deepcopy((old, new))
    kind = old.get("kind")
    if kind != new.get("kind") or kind is None:
        return old, new
    before, after = old["inner"][kind], new["inner"][kind]
    if kind == "function":
        after["header"]["is_const"] &= before["header"]["is_const"]
        after["header"]["is_unsafe"] |= before["header"]["is_unsafe"]
        after["has_body"] &= before["has_body"]
    elif kind == "constant":
        before["const"] = after["const"] = None
    elif kind == "static":
        before["expr"] = after["expr"] = None
    elif kind == "assoc_const":
        after["value"] = before["value"] is not None and after["value"] is not None
        before["value"] = before["value"] is not None
    return old, new


def is_required_trait_item(item):
    default = {"function": "has_body", "assoc_type": "type", "assoc_const": "value"}[item["kind"]]
    return item["inner"][item["kind"]][default] in (None, False)


def is_break(old, new):
    if not (isinstance(old, dict) and isinstance(new, dict)):
        return old != new
    before, after = map(Entry, without_permitted_changes(old, new))
    if before.kind != after.kind or before.fixed != after.fixed:
        return True
    if before.kind == "impl":
        for entry in (before, after):
            entry.members = {k: v for k, v in entry.members.items() if v["kind"] != "function"}
    if any(name not in after.members or is_break(item, after.members[name]) for name, item in before.members.items()):
        return True
    added = [item for name, item in after.members.items() if name not in before.members]
    if before.kind == "trait":
        return any(map(is_required_trait_item, added))
    if before.kind == "enum":
        return bool(added) and not before.open
    if before.kind in ("struct", "union", "variant"):
        return bool(added or after.hides_field) and not (before.open or before.hides_field)
    return False


def breaks_when_added(entry):
    """Whether the new impl can conflict with an impl of a caller."""
    return isinstance(entry, dict) and entry.get("kind") == "impl" and "generic" in entry["inner"]["impl"]["for"]


def breaking_changes(crate, base, head):
    found = []
    for path in sorted(set(base) | set(head)):
        if path not in head:
            found.append(f"{crate}: removed {path}")
            continue
        new = parsed(head[path])
        if breaks_when_added(new) if path not in base else is_break(parsed(base[path]), new):
            digest = hashlib.sha256(head[path].encode()).hexdigest()[:12]
            found.append(f"{crate}: {'changed' if path in base else 'added'} {path} [{digest}]")
    return found


@dataclass(frozen=True)
class Policy:
    baseline: str
    release: str
    entries: list[dict]
    owner_approval: str | None

    @property
    def breaking_window(self):
        return (self.baseline, self.release) == ("0.3.3", "0.4.0")


def baseline_tag(root, baseline):
    if not (root / ".git").exists():
        return ""
    tags = subprocess.run(
        ["git", "tag", "--points-at", "HEAD", "--list", f"v{baseline}"],
        cwd=root, capture_output=True, text=True,
    )
    return tags.stdout.strip() if tags.returncode == 0 else ""


def read_policy(root, baseline, *, tag=None):
    workspace = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    policy = parse_policy((root / "spec/api-approvals.toml").read_text(encoding="utf-8"), baseline, workspace)
    if policy.breaking_window and tag == f"v{baseline}":
        if workspace != baseline or baseline_tag(root, baseline) != tag:
            raise ValueError(f"expected the {tag} checkout for the baseline comparison")
        return Policy(baseline, policy.release, [], None)
    return policy


def parse_policy(text, baseline, workspace):
    approvals = tomllib.loads(text)
    if approvals.get("baseline") != baseline:
        raise ValueError(f"expected baseline {baseline}, found {approvals.get('baseline')!r}")
    release = approvals.get("release")
    if not isinstance(release, str) or not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", release):
        raise ValueError(f"invalid release {release!r}")
    if workspace not in (baseline, release):
        raise ValueError(f"workspace version {workspace} must be {baseline} or {release}")
    entries = approvals.get("break", [])
    if not isinstance(entries, list) or any(not isinstance(e, dict) for e in entries):
        raise ValueError("expected a table for each [[break]] entry")
    policy = Policy(baseline, release, entries, approvals.get("owner_approval"))
    if not policy.breaking_window:
        old_line, old_patch = baseline.rsplit(".", 1)
        new_line, new_patch = release.rsplit(".", 1)
        if old_line != new_line or int(new_patch) <= int(old_patch):
            raise ValueError(f"unsupported API release pair {baseline} to {release}")
    return policy


def approval_errors(found, policy, guide):
    errors = []
    approved = set()
    owner = policy.owner_approval
    if owner is not None or (policy.entries and not policy.breaking_window):
        try:
            valid = isinstance(owner, str) and date.fromisoformat(owner).isoformat() == owner
        except ValueError:
            valid = False
        if not valid:
            errors.append('expected a top-level owner_approval = "YYYY-MM-DD" with a valid date')
    guide_text = ""
    if policy.entries:
        if guide.is_file():
            guide_text = guide.read_text(encoding="utf-8")
        else:
            errors.append(f"approved changes require docs/{guide.name}")
    for entry in policy.entries:
        change = entry.get("change")
        if not isinstance(change, str) or not change.strip():
            errors.append("missing change in [[break]]")
            continue
        if change in approved:
            errors.append(f"duplicate approval: {change}")
        approved.add(change)
        for field in ("reason", "migrate"):
            if not isinstance(entry.get(field), str) or not entry[field].strip():
                errors.append(f"missing {field} for the approval of: {change}")
        removed = change.partition(": removed ")[2].removeprefix("feature ")
        if removed and not re.search(rf"(?<![\w-])(?<!::){re.escape(removed)}(?![\w-]|::)", guide_text):
            errors.append(f"docs/{guide.name} does not name {removed}")
    errors += [f"breaking change that {policy.release} does not approve: {change}" for change in found if change not in approved]
    errors += [f"approval with no breaking change: {change}" for change in sorted(approved - set(found))]
    return errors
