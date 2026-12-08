#!/usr/bin/env python3
"""Unit tests for tools/verify_versions.py."""

from __future__ import annotations

import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import verify_versions  # noqa: E402


def make_workspace(base: Path, version: str = "0.3.0") -> Path:
    (base / "bindings/python/native").mkdir(parents=True)
    (base / "bindings/node/native").mkdir(parents=True)
    (base / "plugins/vscode").mkdir(parents=True)
    (base / "crates/weavon-ast").mkdir(parents=True)

    (base / "Cargo.toml").write_text(
        "[workspace]\n"
        'members = ["crates/weavon-ast"]\n\n'
        "[workspace.package]\n"
        f'version = "{version}"\n\n'
        "[workspace.dependencies]\n"
        f'weavon-core = {{ path = "crates/weavon-core", version = "{version}" }}\n'
        f'weavon-ast = {{ path = "crates/weavon-ast", version = "{version}" }}\n'
        f'weavon-ast-core = {{ path = "crates/weavon-ast-core", version = "={version}" }}\n'
        f'weavon-commonmark-cold = {{ path = "crates/weavon-commonmark-cold", version = "={version}" }}\n',
        encoding="utf-8",
    )
    (base / "crates/weavon-ast/Cargo.toml").write_text(
        '[package]\nname = "weavon-ast"\nversion.workspace = true\n\n'
        "[dependencies]\nweavon-ast-core = { workspace = true }\n",
        encoding="utf-8",
    )
    (base / "bindings/python/pyproject.toml").write_text(
        f'[project]\nname = "weavon"\nversion = "{version}"\n',
        encoding="utf-8",
    )
    (base / "bindings/python/native/Cargo.toml").write_text(
        f'[package]\nname = "weavon-py"\nversion = "{version}"\n',
        encoding="utf-8",
    )
    (base / "bindings/node/package.json").write_text(
        json.dumps({"name": "weavon", "version": version}),
        encoding="utf-8",
    )
    (base / "bindings/node/native/Cargo.toml").write_text(
        f'[package]\nname = "weavon-node"\nversion = "{version}"\n',
        encoding="utf-8",
    )
    (base / "plugins/vscode/package.json").write_text(
        json.dumps({"name": "weavon-vscode", "version": version}),
        encoding="utf-8",
    )
    return base


class VerifyVersionsTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="weavon-versions-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_valid_workspace_passes(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        version, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertEqual(version, "0.3.0")
        self.assertEqual(errors, [])

    def test_planted_wrong_workspace_dependency_pin_fails(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        cargo = root / "Cargo.toml"
        cargo.write_text(
            cargo.read_text(encoding="utf-8").replace(
                'weavon-ast = { path = "crates/weavon-ast", version = "0.3.0" }',
                'weavon-ast = { path = "crates/weavon-ast", version = "0.2.0" }',
            ),
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertTrue(any("workspace.dependencies.weavon-ast" in e for e in errors), errors)

    def test_planted_missing_exact_pin_on_split_crate_fails(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        cargo = root / "Cargo.toml"
        cargo.write_text(
            cargo.read_text(encoding="utf-8").replace(
                'weavon-ast-core = { path = "crates/weavon-ast-core", version = "=0.3.0" }',
                'weavon-ast-core = { path = "crates/weavon-ast-core", version = "0.3.0" }',
            ),
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertTrue(any("workspace.dependencies.weavon-ast-core" in e for e in errors), errors)

    def test_planted_wrong_binding_version_fails(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        (root / "bindings/node/package.json").write_text(
            json.dumps({"name": "weavon", "version": "0.2.9"}),
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertTrue(any("bindings/node/package.json" in e for e in errors), errors)

    def test_planted_prerelease_disallowed_when_publishing(self) -> None:
        root = make_workspace(self.tmp, "0.4.0-rc.1")
        _, errors = verify_versions.check_manifests_and_pins(root, allow_prerelease=False)
        self.assertTrue(any("prerelease manifest version" in e for e in errors), errors)

    def test_planted_plain_string_dep_version_in_crate_manifest_fails(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        (root / "crates/weavon-ast/Cargo.toml").write_text(
            '[package]\nname = "weavon-ast"\nversion.workspace = true\n\n'
            '[dependencies]\nweavon-core = "0.1.0"\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertTrue(any("crates/weavon-ast/Cargo.toml [dependencies.weavon-core]" in e for e in errors), errors)

    def test_planted_target_dev_dependency_pin_in_crate_manifest_fails(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        (root / "crates/weavon-ast/Cargo.toml").write_text(
            '[package]\nname = "weavon-ast"\nversion.workspace = true\n\n'
            "[target.'cfg(windows)'.dev-dependencies]\n"
            'weavon-core = { path = "../weavon-core", version = "0.1.0" }\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertTrue(
            any("target.cfg(windows).dev-dependencies.weavon-core" in e for e in errors),
            errors,
        )

    def test_planted_renamed_dependency_in_member_manifest_fails(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        (root / "crates/weavon-ast/Cargo.toml").write_text(
            '[package]\nname = "weavon-ast"\nversion.workspace = true\n\n'
            '[dependencies]\nast = { package = "weavon-ast", path = "../weavon-ast", version = "0.1.0" }\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertTrue(any("weavon-ast" in e for e in errors), errors)

    def test_planted_renamed_dependency_in_workspace_dependencies_fails(self) -> None:
        root = make_workspace(self.tmp, "0.3.0")
        cargo = root / "Cargo.toml"
        cargo.write_text(
            cargo.read_text(encoding="utf-8")
            + 'ast = { package = "weavon-ast", path = "crates/weavon-ast", version = "0.1.0" }\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected="0.3.0", tag="v0.3.0")
        self.assertTrue(any("weavon-ast" in e for e in errors), errors)

    def test_real_repository_passes(self) -> None:
        self.assertEqual(verify_versions.main(["--root", str(verify_versions.ROOT)]), 0)


if __name__ == "__main__":
    unittest.main()
