#!/usr/bin/env python3
"""Verify release tags, package manifest versions, and internal dependency pins."""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

SEMVER_TAG_RE = re.compile(r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?")
STABLE_TAG_RE = re.compile(r"v\d+\.\d+\.\d+")
SHA40_RE = re.compile(r"[0-9a-f]{40}")


def historical_pins(tag: str) -> bool:
    if not SEMVER_TAG_RE.fullmatch(tag):
        return False
    version = tag[1:].partition("-")[0]
    return tuple(map(int, version.split("."))) < (0, 4, 0)


def pin_errors(
    manifest: str, section: str, table: dict, target: str, *, tag: str = "",
    root: Path = ROOT, private: set[Path] | None = None,
) -> list[str]:
    errors = []
    historical = historical_pins(tag)
    workspace = section == "workspace.dependencies"
    found = False
    for key, spec in table.items():
        package = spec.get("package", key) if isinstance(spec, dict) else key
        core_path = False
        if private is not None and isinstance(spec, dict) and "path" in spec:
            path = ((root / manifest).parent / spec["path"]).resolve()
            core_path = path.is_relative_to((root / "crates").resolve())
            if not core_path and path in private:
                continue
        if not core_path and package != "weavon" and not package.startswith("weavon-"):
            continue
        found = True
        version = spec.get("version") if isinstance(spec, dict) else spec
        inherited = isinstance(spec, dict) and spec.get("workspace") is True and "path" not in spec
        if version is None and not workspace and (private is None or inherited):
            continue
        split = package.endswith("-cold") or (package.endswith("-core") and package != "weavon-core")
        expected = target if historical and not split else f"={target}"
        if version != expected:
            label = f"{key} ({package})" if key != package else package
            errors.append(
                f"Internal pin mismatch in {manifest} [{section}.{label}]: "
                f"expected '{expected}', found '{version}'."
            )
    if workspace and not found:
        errors.append(f"{manifest} [workspace.dependencies] has no internal weavon dependencies.")
    return errors


def check_manifests_and_pins(
    root: Path,
    expected: str | None = None,
    *,
    tag: str = "",
    allow_prerelease: bool = True,
) -> tuple[str, list[str]]:
    """Verify all manifests and internal dependency pins match.

    Returns (version, errors).
    """
    errors: list[str] = []

    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    pyproject = tomllib.loads((root / "bindings/python/pyproject.toml").read_text(encoding="utf-8"))
    node_pkg = json.loads((root / "bindings/node/package.json").read_text(encoding="utf-8"))
    py_native = tomllib.loads((root / "bindings/python/native/Cargo.toml").read_text(encoding="utf-8"))
    node_native = tomllib.loads((root / "bindings/node/native/Cargo.toml").read_text(encoding="utf-8"))
    vscode_pkg = json.loads((root / "plugins/vscode/package.json").read_text(encoding="utf-8"))

    manifests = {
        "Cargo.toml [workspace.package]": cargo["workspace"]["package"]["version"],
        "bindings/python/pyproject.toml [project]": pyproject["project"]["version"],
        "bindings/node/package.json": node_pkg["version"],
        "bindings/python/native/Cargo.toml [package]": py_native["package"]["version"],
        "bindings/node/native/Cargo.toml [package]": node_native["package"]["version"],
        "plugins/vscode/package.json": vscode_pkg["version"],
    }

    target = expected if expected is not None else manifests["Cargo.toml [workspace.package]"]
    if tag and tag != f"v{target}":
        errors.append(f"Release tag '{tag}' does not match version '{target}'.")

    for name, version in manifests.items():
        if "-" in version and not allow_prerelease:
            errors.append(f"Refusing to publish prerelease manifest version '{version}' in {name}.")
        if version != target:
            label = f" (from tag '{tag}')" if tag else ""
            errors.append(
                f"Version mismatch in {name}: expected '{target}'{label}, found '{version}'."
            )

    dependencies = cargo["workspace"].get("dependencies", {})
    errors.extend(pin_errors("Cargo.toml", "workspace.dependencies", dependencies, target, tag=tag))

    def check_crate_manifest(manifest_rel: str, private: set[Path] | None = None) -> None:
        manifest_path = root / manifest_rel
        if not manifest_path.is_file():
            return
        data = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        sections = [("", data), *((f"target.{cfg}.", table) for cfg, table in data.get("target", {}).items())]
        for prefix, section in sections:
            for table in ("dependencies", "dev-dependencies", "build-dependencies"):
                errors.extend(pin_errors(
                    manifest_rel, prefix + table, section.get(table, {}), target,
                    tag=tag if private is None else "", root=root, private=private,
                ))

    # Check member and native binding manifests for hardcoded internal dependency versions.
    for member in cargo.get("workspace", {}).get("members", []):
        check_crate_manifest(f"{member}/Cargo.toml")
    check_crate_manifest("bindings/python/native/Cargo.toml")
    check_crate_manifest("bindings/node/native/Cargo.toml")

    companions = root / "companions/Cargo.toml"
    if companions.is_file():
        workspace = tomllib.loads(companions.read_text(encoding="utf-8"))["workspace"]
        members = workspace.get("members", [])
        private = {(companions.parent / member).resolve() for member in members}
        errors.extend(pin_errors(
            "companions/Cargo.toml", "workspace.dependencies", workspace.get("dependencies", {}),
            target, root=root, private=private,
        ))
        for member in members:
            check_crate_manifest(f"companions/{member}/Cargo.toml", private)

    return target, errors


def resolve_publish_target(
    root: Path,
    *,
    event_name: str,
    dry_run: bool,
    input_tag: str,
    ref_type: str,
    ref_name: str,
) -> tuple[str, str | None, str]:
    """Validate publish workflow git state and return (head_sha, expected_version, tag)."""
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    if not SHA40_RE.fullmatch(head):
        raise ValueError(f"Unexpected HEAD commit SHA '{head}'.")

    tag = ""
    if event_name == "push":
        if ref_type != "tag":
            raise ValueError(f"Refusing to publish from non-tag push ref '{ref_name}'.")
        tag = ref_name
    elif event_name == "workflow_dispatch":
        if input_tag:
            tag = input_tag
        elif not dry_run:
            raise ValueError(
                "workflow_dispatch with dry-run=false requires an exact vX.Y.Z tag input "
                "(never publish untagged branch commits)."
            )
        elif ref_type == "tag":
            tag = ref_name
    else:
        raise ValueError(f"Unsupported event '{event_name}'.")

    expected: str | None = None
    if tag:
        if "-" in tag:
            raise ValueError(f"Refusing to publish prerelease tag '{tag}' to stable registries.")
        if not STABLE_TAG_RE.fullmatch(tag):
            raise ValueError(f"Release tag '{tag}' must match vX.Y.Z (for example v0.3.3).")
        resolved = subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", f"refs/tags/{tag}^{{commit}}"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if resolved.returncode != 0:
            raise ValueError(f"Tag '{tag}' does not resolve to an existing git tag.")
        tag_commit = resolved.stdout.strip()
        if tag_commit != head:
            raise ValueError(
                f"Tag '{tag}' resolves to {tag_commit}, which does not match HEAD ({head})."
            )
        expected = tag[1:]

    return head, expected, tag


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT, help="Workspace root directory")
    parser.add_argument("--tag", default="", help="Release tag vX.Y.Z (or vX.Y.Z-prerelease)")
    parser.add_argument(
        "--allow-prerelease",
        action="store_true",
        help="Allow prerelease versions when checking --tag",
    )
    parser.add_argument(
        "--publish",
        action="store_true",
        help="Run publish workflow git-tag validation using workflow environment variables",
    )
    args = parser.parse_args(argv)
    root = args.root.resolve()

    if args.publish:
        dry_run = os.environ.get("DRY_RUN", "false").lower() == "true"
        try:
            head, expected, tag = resolve_publish_target(
                root,
                event_name=os.environ.get("EVENT_NAME", "").strip(),
                dry_run=dry_run,
                input_tag=os.environ.get("INPUT_TAG", "").strip(),
                ref_type=os.environ.get("REF_TYPE", "").strip(),
                ref_name=os.environ.get("REF_NAME", "").strip(),
            )
        except ValueError as err:
            print(str(err), file=sys.stderr)
            return 1

        version, errors = check_manifests_and_pins(
            root,
            expected=expected,
            tag=tag,
            allow_prerelease=dry_run,
        )
        if errors:
            for err in errors:
                print(err, file=sys.stderr)
            return 1

        github_output = os.environ.get("GITHUB_OUTPUT")
        if github_output:
            with open(github_output, "a", encoding="utf-8") as fh:
                fh.write(f"sha={head}\n")
        print(f"Verified all manifests and internal pins match version {version} at commit {head}.")
        return 0

    expected = None
    tag = args.tag.strip()
    if tag:
        pattern = SEMVER_TAG_RE if args.allow_prerelease else STABLE_TAG_RE
        if not pattern.fullmatch(tag):
            print(f"Release tag '{tag}' does not match the expected format.", file=sys.stderr)
            return 1
        expected = tag[1:]

    version, errors = check_manifests_and_pins(
        root,
        expected=expected,
        tag=tag,
        allow_prerelease=args.allow_prerelease or not tag,
    )
    if errors:
        for err in errors:
            print(err, file=sys.stderr)
        return 1

    suffix = f" for tag {tag}" if tag else ""
    print(f"Verified all manifests and internal pins match version {version}{suffix}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
