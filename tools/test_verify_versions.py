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
from same_behaviour import api_breaks  # noqa: E402

FIXTURE_VERSION = "9.9.9"
FIXTURE_TAG = f"v{FIXTURE_VERSION}"


def make_workspace(base: Path, version: str = FIXTURE_VERSION) -> Path:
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
        f'weavon-core = {{ path = "crates/weavon-core", version = "={version}" }}\n'
        f'weavon-ast = {{ path = "crates/weavon-ast", version = "={version}" }}\n'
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
        root = make_workspace(self.tmp)
        version, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertEqual(version, FIXTURE_VERSION)
        self.assertEqual(errors, [])

    def test_only_explicit_historical_tags_use_the_old_split_crate_rule(self) -> None:
        root = make_workspace(self.tmp, "0.3.3")
        cargo = root / "Cargo.toml"
        old = cargo.read_text(encoding="utf-8").replace('version = "=0.3.3"', 'version = "0.3.3"', 2)
        cargo.write_text(old, encoding="utf-8")
        member = root / "crates/weavon-ast/Cargo.toml"
        member.write_text('[dependencies]\nlib = { package = "weavon", version = "0.3.3" }\n', encoding="utf-8")
        self.assertEqual(verify_versions.main(["--root", str(root), "--tag", "v0.3.3"]), 0)
        self.assertEqual(len(verify_versions.check_manifests_and_pins(root)[1]), 3)
        for bad in (
            old.replace('version = "=0.3.3"', 'version = "0.3.3"'),
            old.replace('version = "0.3.3"', 'version = "0.3.2"', 2),
        ):
            with self.subTest(manifest=bad):
                cargo.write_text(bad, encoding="utf-8")
                _, errors = verify_versions.check_manifests_and_pins(root, "0.3.3", tag="v0.3.3")
                self.assertTrue(any("Internal pin mismatch" in e for e in errors), errors)
        cargo.write_text(old, encoding="utf-8")
        member.write_text('[dependencies]\nlib = { package = "weavon", version = "0.3.2" }\n', encoding="utf-8")
        self.assertIn("dependencies.lib", verify_versions.check_manifests_and_pins(root, tag="v0.3.3")[1][0])

    def test_modern_tags_require_exact_pins_in_both_tables(self) -> None:
        for version in ("0.4.0-rc.1", "0.4.0", "0.10.0", "1.0.0"):
            with self.subTest(version=version):
                root = make_workspace(self.tmp / version, version)
                self.assertEqual(verify_versions.check_manifests_and_pins(root, tag=f"v{version}")[1], [])
                cargo = root / "Cargo.toml"
                text = cargo.read_text(encoding="utf-8")
                cargo.write_text(text.replace(f'"={version}"', f'"{version}"', 1), encoding="utf-8")
                member = root / "crates/weavon-ast/Cargo.toml"
                member.write_text(f'[dependencies]\nweavon = "{version}"\n', encoding="utf-8")
                _, errors = verify_versions.check_manifests_and_pins(root, version, tag=f"v{version}")
                self.assertEqual(len(errors), 2, errors)
                self.assertTrue(all(f"expected '={version}'" in e for e in errors), errors)

    def test_planted_wrong_workspace_dependency_pin_fails(self) -> None:
        root = make_workspace(self.tmp)
        cargo = root / "Cargo.toml"
        cargo.write_text(
            cargo.read_text(encoding="utf-8").replace(
                f'weavon-ast = {{ path = "crates/weavon-ast", version = "={FIXTURE_VERSION}" }}',
                'weavon-ast = { path = "crates/weavon-ast", version = "=0.2.0" }',
            ),
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertTrue(any("workspace.dependencies.weavon-ast" in e for e in errors), errors)

    def test_planted_missing_exact_pin_on_split_crate_fails(self) -> None:
        root = make_workspace(self.tmp)
        cargo = root / "Cargo.toml"
        cargo.write_text(
            cargo.read_text(encoding="utf-8").replace(
                f'weavon-ast-core = {{ path = "crates/weavon-ast-core", version = "={FIXTURE_VERSION}" }}',
                f'weavon-ast-core = {{ path = "crates/weavon-ast-core", version = "{FIXTURE_VERSION}" }}',
            ),
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertTrue(any("workspace.dependencies.weavon-ast-core" in e for e in errors), errors)

    def test_planted_wrong_binding_version_fails(self) -> None:
        root = make_workspace(self.tmp)
        (root / "bindings/node/package.json").write_text(
            json.dumps({"name": "weavon", "version": "0.2.9"}),
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertTrue(any("bindings/node/package.json" in e for e in errors), errors)

    def test_planted_prerelease_disallowed_when_publishing(self) -> None:
        root = make_workspace(self.tmp, "0.4.0-rc.1")
        _, errors = verify_versions.check_manifests_and_pins(root, allow_prerelease=False)
        self.assertTrue(any("prerelease manifest version" in e for e in errors), errors)

    def test_planted_plain_string_dep_version_in_crate_manifest_fails(self) -> None:
        root = make_workspace(self.tmp)
        (root / "crates/weavon-ast/Cargo.toml").write_text(
            '[package]\nname = "weavon-ast"\nversion.workspace = true\n\n'
            '[dependencies]\nweavon-core = "0.1.0"\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertTrue(any("crates/weavon-ast/Cargo.toml [dependencies.weavon-core]" in e for e in errors), errors)

    def test_planted_target_dev_dependency_pin_in_crate_manifest_fails(self) -> None:
        root = make_workspace(self.tmp)
        (root / "crates/weavon-ast/Cargo.toml").write_text(
            '[package]\nname = "weavon-ast"\nversion.workspace = true\n\n'
            "[target.'cfg(windows)'.dev-dependencies]\n"
            'weavon-core = { path = "../weavon-core", version = "0.1.0" }\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertTrue(
            any("target.cfg(windows).dev-dependencies.weavon-core" in e for e in errors),
            errors,
        )

    def test_planted_renamed_dependency_in_member_manifest_fails(self) -> None:
        root = make_workspace(self.tmp)
        (root / "crates/weavon-ast/Cargo.toml").write_text(
            '[package]\nname = "weavon-ast"\nversion.workspace = true\n\n'
            '[dependencies]\nast = { package = "weavon-ast", path = "../weavon-ast", version = "0.1.0" }\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertTrue(any("weavon-ast" in e for e in errors), errors)

    def test_planted_renamed_dependency_in_workspace_dependencies_fails(self) -> None:
        root = make_workspace(self.tmp)
        cargo = root / "Cargo.toml"
        cargo.write_text(
            cargo.read_text(encoding="utf-8")
            + 'ast = { package = "weavon-ast", path = "crates/weavon-ast", version = "0.1.0" }\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, expected=FIXTURE_VERSION, tag=FIXTURE_TAG)
        self.assertTrue(any("weavon-ast" in e for e in errors), errors)

    def test_only_exact_versions_pass_for_renamed_and_optional_dependencies(self) -> None:
        root = make_workspace(self.tmp)
        workspace = root / "Cargo.toml"
        original = workspace.read_text(encoding="utf-8")
        member = root / "crates/weavon-ast/Cargo.toml"
        for pin in ("9.9.9", "^9.9.9", "~9.9.9", "==9.9.9", "=9.9.8", "=9.9.9"):
            with self.subTest(pin=pin):
                workspace.write_text(original + f'core = {{ package = "weavon-core", version = "{pin}" }}\n', encoding="utf-8")
                member.write_text(
                    '[dependencies]\nweavon-ast-core.workspace = true\n'
                    f'facade = {{ package = "weavon", version = "{pin}", optional = true }}\n'
                    '[dev-dependencies]\nweavon-harness = { path = "../weavon-harness" }\n'
                    "[target.'cfg(unix)'.dev-dependencies]\n"
                    f'weavon-core = "{pin}"\n'
                    "[target.'cfg(windows)'.build-dependencies]\n"
                    f'ast = {{ package = "weavon-ast", version = "{pin}" }}\n',
                    encoding="utf-8",
                )
                _, errors = verify_versions.check_manifests_and_pins(root)
                if pin == "=9.9.9":
                    self.assertEqual(errors, [])
                else:
                    self.assertEqual(len(errors), 4, errors)
                    for label in ("workspace.dependencies.core", "dependencies.facade", "dev-dependencies.weavon-core", "build-dependencies.ast"):
                        self.assertTrue(any(label in e and "expected '=9.9.9'" in e for e in errors), errors)

    def test_planted_wrong_companions_workspace_pin_fails(self) -> None:
        root = make_workspace(self.tmp)
        companions = root / "companions"
        (companions / "press").mkdir(parents=True)
        manifest = companions / "Cargo.toml"
        member = companions / "press/Cargo.toml"
        manifest.write_text(
            '[workspace]\nmembers = ["press"]\n\n'
            '[workspace.dependencies]\n'
            'weavon-press-service = { path = "press" }\n'
            'weavon-base = { path = "../crates/weavon-base", version = "=8.8.8" }\n',
            encoding="utf-8",
        )
        member.write_text(
            '[package]\nname = "weavon-press-service"\nversion = "1.0.0"\n\n'
            '[dependencies]\nweavon-base.workspace = true\n'
            '[dev-dependencies]\ncore = { package = "weavon-core", version = "=8.8.8" }\n',
            encoding="utf-8",
        )
        _, errors = verify_versions.check_manifests_and_pins(root, tag=FIXTURE_TAG)
        self.assertEqual(len(errors), 2, errors)
        self.assertIn("companions/Cargo.toml [workspace.dependencies.weavon-base]", errors[0])
        self.assertIn("companions/press/Cargo.toml [dev-dependencies.core (weavon-core)]", errors[1])
        for path in (manifest, member):
            text = path.read_text(encoding="utf-8").replace("=8.8.8", f"={FIXTURE_VERSION}")
            path.write_text(text, encoding="utf-8")
        self.assertEqual(verify_versions.check_manifests_and_pins(root, tag=FIXTURE_TAG)[1], [])
        text = manifest.read_text(encoding="utf-8").replace(f', version = "={FIXTURE_VERSION}"', "")
        manifest.write_text(text, encoding="utf-8")
        _, errors = verify_versions.check_manifests_and_pins(root)
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("workspace.dependencies.weavon-base", errors[0])

    def test_companion_member_must_pin_direct_root_paths(self) -> None:
        root = make_workspace(self.tmp)
        companions = root / "companions"
        (companions / "press").mkdir(parents=True)
        (companions / "Cargo.toml").write_text(
            '[workspace]\nmembers = ["press", "private"]\n'
            '[workspace.dependencies]\n'
            f'weavon-base = {{ path = "../crates/weavon-base", version = "={FIXTURE_VERSION}" }}\n',
            encoding="utf-8",
        )
        member = companions / "press/Cargo.toml"
        for dep in (
            'weavon-base = { path = "../../crates/weavon-base" }',
            'alias = { package = "weavon-base", path = "../../crates/weavon-base" }',
            'alias = { path = "../../crates/weavon-base" }',
        ):
            with self.subTest(dep=dep):
                member.write_text(f"[dependencies]\n{dep}\n", encoding="utf-8")
                _, errors = verify_versions.check_manifests_and_pins(root)
                self.assertEqual(len(errors), 1, errors)
                self.assertIn("companions/press/Cargo.toml", errors[0])
                self.assertIn(f"expected '={FIXTURE_VERSION}', found 'None'", errors[0])
        member.write_text(
            '[dependencies]\nweavon-base.workspace = true\n'
            'weavon-private = { path = "../private" }\n'
            "[target.'cfg(windows)'.build-dependencies]\n"
            f'base = {{ package = "weavon-base", path = "../../crates/weavon-base", version = "={FIXTURE_VERSION}" }}\n',
            encoding="utf-8",
        )
        self.assertEqual(verify_versions.check_manifests_and_pins(root)[1], [])

    def test_real_repository_passes(self) -> None:
        tag = api_breaks.baseline_tag(verify_versions.ROOT, "0.3.3")
        self.assertEqual(verify_versions.main(["--root", str(verify_versions.ROOT), "--tag", tag]), 0)


if __name__ == "__main__":
    unittest.main()
