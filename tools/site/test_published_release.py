"""Tests for tools/site/published_release.py in both release phases.

Before the tag, the manifests and the README release badge state the previous release.
After the release, new result files record the new release assets, and
`packaging/update_manifests.py` writes the same assets into the manifests.
"""

from __future__ import annotations

import hashlib
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT / "packaging"))

import published_release as PR  # noqa: E402
import update_manifests  # noqa: E402

PREVIOUS = "8.1.0"
SOURCE = "8.2.0"
DATES = {PREVIOUS: "2031-01-02", SOURCE: "2031-02-03"}
RECORDS = ("benchmarks/results/a-macos-arm64.json", "benchmarks/results/a-linux-x86_64.json")
TARGETS = PR.REQUIRED_TARGETS


def digest(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def record(version: str) -> dict:
    tag = f"v{version}"
    return {
        "tag": tag,
        "repo": PR.REPO,
        "source": PR.SOURCE,
        "targets": [
            {"target": t, "archive_name": update_manifests.archive_name(tag, t), "archive_sha256": digest(f"{tag}/{t}")}
            for t in TARGETS
        ],
    }


def write_manifests(root: Path, version: str) -> None:
    """Writes the manifests and the badge of `version` the way a maintainer does after a release."""
    tag = f"v{version}"
    rec = record(version)
    sums = "".join(f"{t['archive_sha256']}  {t['archive_name']}\n" for t in rec["targets"])
    update_manifests.update(tag, sums, root / "packaging")
    windows = next(t for t in rec["targets"] if t["target"] == PR.SCOOP_TARGET)
    stem = windows["archive_name"].removesuffix(".zip")
    edits = {
        PR.WINGET_VERSION: [(r"^PackageVersion: .*$", f"PackageVersion: {version}")],
        PR.WINGET_LOCALE: [
            (r"^PackageVersion: .*$", f"PackageVersion: {version}"),
            (r"^ReleaseNotesUrl: .*$", f"ReleaseNotesUrl: https://github.com/{PR.REPO}/releases/tag/{tag}"),
        ],
        PR.WINGET_INSTALLER: [
            (r"^PackageVersion: .*$", f"PackageVersion: {version}"),
            (r"RelativeFilePath: .*$", f"RelativeFilePath: {stem}\\weavon.exe"),
            (r"InstallerUrl: .*$", f"InstallerUrl: {update_manifests.RELEASES}/{tag}/{windows['archive_name']}"),
            (r"InstallerSha256: .*$", f"InstallerSha256: {windows['archive_sha256'].upper()}"),
            (r"^ReleaseDate: .*$", f"ReleaseDate: {DATES[version]}"),
        ],
        PR.HOMEBREW_CORE: [
            (r'^  url ".*"$', f'  url "https://github.com/{PR.REPO}/archive/refs/tags/{tag}.tar.gz"'),
            (r'^  sha256 ".*"$', f'  sha256 "{digest(f"source {tag}")}"'),
        ],
    }
    for rel, subs in edits.items():
        path = root / rel
        text = path.read_text(encoding="utf-8")
        for pattern, new in subs:
            text, count = re.subn(pattern, lambda _m, new=new: new, text, flags=re.M)
            assert count == 1, (rel, pattern)
        path.write_text(text, encoding="utf-8")
    (root / PR.README).write_text(badge(tag) + "\n", encoding="utf-8")


def badge(tag: str, alt: str | None = None) -> str:
    return (
        f'<p><a href="https://github.com/{PR.REPO}/releases/tag/{tag}"><img alt="Release {alt or tag}" '
        f'src="https://{PR.BADGE_MARK}{tag}-0b0b0b"></a></p>'
    )


class PublishedReleaseTest(unittest.TestCase):
    def setUp(self) -> None:
        self.root = Path(tempfile.mkdtemp(prefix="weavon-published-"))
        self.addCleanup(shutil.rmtree, self.root, True)
        shutil.copytree(ROOT / "packaging", self.root / "packaging", ignore=shutil.ignore_patterns("__pycache__", "._*"))

    def failures(self, records: dict[str, dict], source: str = SOURCE) -> list[PR.Check]:
        release, checks = PR.load_release(records)
        self.assertIsNotNone(release, checks)
        checks.append(PR.check_version(release.version, source, list(DATES), RECORDS[0]))
        checks.extend(PR.check_files(self.root, release, DATES[release.version]))
        return [c for c in checks if not c.ok]

    def edit(self, rel: str, old: str, new: str) -> None:
        path = self.root / rel
        text = path.read_text(encoding="utf-8")
        self.assertEqual(text.count(old), 1, old)
        path.write_text(text.replace(old, new), encoding="utf-8")

    def assert_fails_at(self, failures: list[PR.Check], rel: str) -> None:
        self.assertIn(rel, {c.path for c in failures}, failures)

    def test_before_the_tag_the_manifests_state_the_previous_release(self) -> None:
        write_manifests(self.root, PREVIOUS)
        self.assertEqual(self.failures({r: record(PREVIOUS) for r in RECORDS}), [])

    def test_after_the_release_the_records_and_manifests_update_together(self) -> None:
        write_manifests(self.root, SOURCE)
        self.assertEqual(self.failures({r: record(SOURCE) for r in RECORDS}), [])

    def test_new_records_reject_the_manifests_of_the_old_release(self) -> None:
        write_manifests(self.root, PREVIOUS)
        failures = self.failures({r: record(SOURCE) for r in RECORDS})
        for rel in (*PR.MANIFESTS, PR.README):
            self.assert_fails_at(failures, rel)

    def test_one_manifest_left_on_the_old_release_fails(self) -> None:
        write_manifests(self.root, SOURCE)
        self.edit(PR.WINGET_VERSION, f"PackageVersion: {SOURCE}", f"PackageVersion: {PREVIOUS}")
        failures = self.failures({r: record(SOURCE) for r in RECORDS})
        self.assertEqual({c.path for c in failures}, {PR.WINGET_VERSION})

    def test_an_aur_pkgbuild_left_on_the_old_release_fails(self) -> None:
        write_manifests(self.root, SOURCE)
        self.edit(PR.AUR, f"pkgver={SOURCE}", f"pkgver={PREVIOUS}")
        failures = self.failures({r: record(SOURCE) for r in RECORDS})
        self.assertEqual({c.path for c in failures}, {PR.AUR})

    def test_a_wrong_url_or_checksum_fails(self) -> None:
        rec = record(SOURCE)
        good = {t["target"]: t for t in rec["targets"]}
        cases = (
            (PR.HOMEBREW, f"{update_manifests.RELEASES}/", "https://example.org/weavon/releases/download/"),
            (PR.HOMEBREW, good["x86_64-apple-darwin"]["archive_sha256"], digest("other")),
            (PR.SCOOP, good[PR.SCOOP_TARGET]["archive_sha256"], digest("other")),
            (PR.WINGET_INSTALLER, good[PR.SCOOP_TARGET]["archive_sha256"].upper(), digest("other").upper()),
            (PR.WINGET_INSTALLER, f"ReleaseDate: {DATES[SOURCE]}", f"ReleaseDate: {DATES[PREVIOUS]}"),
            (PR.HOMEBREW_CORE, digest(f"source v{SOURCE}"), "0" * 64),
            (PR.HOMEBREW_CORE, digest(f"source v{SOURCE}"), "not-a-digest"),
            (PR.AUR, f"{update_manifests.RELEASES}/", "https://example.org/weavon/releases/download/"),
            (PR.AUR, good["x86_64-unknown-linux-musl"]["archive_sha256"], digest("other")),
            (PR.AUR, good["aarch64-unknown-linux-musl"]["archive_sha256"], digest("other")),
            (PR.SRCINFO, good["x86_64-unknown-linux-musl"]["archive_sha256"], digest("other")),
            (PR.SRCINFO, good["aarch64-unknown-linux-musl"]["archive_name"], "other.tar.gz"),
        )
        for rel, old, new in cases:
            with self.subTest(rel=rel, new=new):
                write_manifests(self.root, SOURCE)
                text = (self.root / rel).read_text(encoding="utf-8")
                (self.root / rel).write_text(text.replace(old, new, 1), encoding="utf-8")
                self.assert_fails_at(self.failures({r: rec for r in RECORDS}), rel)

    def test_a_homebrew_url_in_the_wrong_block_fails(self) -> None:
        write_manifests(self.root, SOURCE)
        text = (self.root / PR.HOMEBREW).read_text(encoding="utf-8")
        arm = re.search(r'url "[^"]*-aarch64-apple-darwin\.tar\.gz"', text).group(0)
        intel = re.search(r'url "[^"]*-x86_64-apple-darwin\.tar\.gz"', text).group(0)
        swapped = text.replace(arm, "ARM").replace(intel, arm).replace("ARM", intel)
        (self.root / PR.HOMEBREW).write_text(swapped, encoding="utf-8")
        self.assert_fails_at(self.failures({r: record(SOURCE) for r in RECORDS}), PR.HOMEBREW)

    def test_a_badge_part_with_another_release_fails(self) -> None:
        write_manifests(self.root, SOURCE)
        (self.root / PR.README).write_text(badge(f"v{SOURCE}", alt=f"v{PREVIOUS}") + "\n", encoding="utf-8")
        failures = self.failures({r: record(SOURCE) for r in RECORDS})
        self.assertEqual([(c.path, c.found) for c in failures], [(PR.README, f"v{PREVIOUS}")])

    def test_the_release_is_the_source_version_or_the_release_before_it(self) -> None:
        older = "8.0.0"
        released = [older, PREVIOUS, SOURCE]
        for version, ok in ((SOURCE, True), (PREVIOUS, True), (older, False), ("8.3.0", False)):
            with self.subTest(version=version):
                release, _ = PR.load_release({RECORDS[0]: record(version)})
                self.assertEqual(PR.check_version(release.version, SOURCE, released, RECORDS[0]).ok, ok)

    def test_a_record_of_another_repository_or_source_fails(self) -> None:
        for key, value in (("repo", "someone/weavon"), ("source", "local-build")):
            with self.subTest(key=key):
                rec = record(SOURCE) | {key: value}
                _, checks = PR.load_release({RECORDS[0]: rec})
                self.assertIn((RECORDS[0], value), [(c.path, c.found) for c in checks if not c.ok])

    def test_records_of_different_releases_fail(self) -> None:
        _, checks = PR.load_release({RECORDS[0]: record(SOURCE), RECORDS[1]: record(PREVIOUS)})
        self.assertTrue([c for c in checks if not c.ok])

    def test_a_record_with_a_placeholder_or_missing_archive_fails(self) -> None:
        zero = record(SOURCE)
        zero["targets"][-1]["archive_sha256"] = "0" * 64
        _, checks = PR.load_release({RECORDS[0]: zero})
        self.assertIn("0" * 64, [c.found for c in checks if not c.ok])
        missing = record(SOURCE)
        missing["targets"] = [t for t in missing["targets"] if t["target"] != PR.SCOOP_TARGET]
        release, checks = PR.load_release({RECORDS[0]: missing})
        self.assertIsNone(release)
        self.assertTrue([c for c in checks if not c.ok])


if __name__ == "__main__":
    unittest.main()
